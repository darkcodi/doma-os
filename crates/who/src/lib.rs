//! Which programs have started a process, up to where somebody signed in, and whether the owner typed it.
//!
//! ```no_run
//! let chain = doma_who::Reader::default().of_pid(4711).expect("it runs");
//! chain.typed(); // The owner has typed it in Terminal, and no program or script is in between. That says nothing about what it does.
//! chain.asker().people(); // "Claude Code", for a sentence.
//! chain.line(); // "claude › bash › sudo"
//! ```
//!
//! **What it rests on:** a program can choose its own name and words, but not who has started it. When a program ends, what it had
//! started belongs to systemd. So a chain with a hole in it ends there, and nobody typed that.
//!
//! **What it can't see:** a program that turns into another one (`exec`) leaves no trace. So `./program`, typed in Terminal, can
//! turn into `sudo rm`, and that looks as if somebody had typed it. What such a program starts is seen.

pub mod display;
pub mod electron;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod inside;
mod kind;
mod read;
mod session;
mod stat;

pub use inside::{Code, Inside};
pub use kind::Kind;
pub use session::{is_own_desktop, other_end, settle};
pub use stat::Stat;

use read::up_to as read_up_to;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::fs;
use std::net::IpAddr;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Nobody starts programs that deep, except on purpose.
const DEEPEST: usize = 256;
/// So much of the words of a program is read.
const LONGEST: usize = 64 * 1024;
/// The kernel starts nothing with a longer environment. What stands behind a long one counts as well.
const WHOLE: usize = 8 << 20;

const BUILDERS: [&str; 24] = [
    "npm",
    "npm-cli.js",
    "npx",
    "npx-cli.js",
    "pnpm",
    "pnpm.cjs",
    "pnpx",
    "yarn",
    "yarn.js",
    "yarnpkg",
    "bun",
    "bunx",
    "pip",
    "pip3",
    "uv",
    "uvx",
    "poetry",
    "gem",
    "bundle",
    "make",
    "gmake",
    "ninja",
    "meson",
    "cmake",
];

/// One program in a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub pid: i32,
    /// See [`Stat::start`]. Together with the number, it names one process for good.
    pub start: u64,
    /// Who runs it, which is root for `sudo`.
    pub user: u32,
    /// The file it runs. None if this reader may not know, because the program belongs to somebody else.
    pub file: Option<PathBuf>,
    /// The words it was started with.
    pub words: Vec<String>,
    /// The folder it works in.
    pub folder: Option<PathBuf>,
    pub kind: Kind,
    /// As in a chain: `claude`, `install.sh`, `build script of ring`. It comes from strangers, so clean it before it is shown.
    pub name: String,
    stat: Stat,
    /// For a program of Doma: the service of systemd that it belongs to, such as `doma-notifications.service`.
    unit: String,
    /// It is one of Doma's own files, and nothing else was loaded into it. Its name alone says nothing.
    is_real: bool,
    /// Its environment names the desktop, the bus and the folder that every program of its user has. Whoever asks systemd to start a
    /// program can name others, with a desktop behind them that clicks by itself.
    is_at_home: bool,
    /// Its environment says where its tools are, in place of the system.
    has_other_tools: bool,
    /// Its limit, by which the session manager marks what it starts, see [`MARK`]. 0 if nobody knows. Only for parts of Doma and terminals.
    mark: u64,
    /// For a program of Doma: it is being looked into, or somebody can answer its calls in place of the kernel. Whoever starts a program can
    /// arrange that, and it stays with `exec`. No service of Doma has such a filter of its own.
    is_watched: bool,
    /// It has a user namespace of its own, as a sandbox does. In there, a program can be root for itself, and change even the file that
    /// the kernel names for it.
    is_elsewhere: bool,
}

impl Program {
    pub fn key(&self) -> (i32, u64) {
        (self.pid, self.start)
    }

    /// For a sentence: `Claude Code`, `A build script of shop`, `install.sh`. Clean it before it is shown.
    pub fn people(&self) -> String {
        kind::for_people(&self.kind, &self.name)
    }

    fn is_root(&self) -> bool {
        self.user == 0
    }

    /// For a service: it hasn't started anywhere else, and nobody is known to stand between it and the kernel.
    fn is_untouched(&self) -> bool {
        self.mark >= UNMARKED && !self.is_watched
    }
}

/// Where a chain ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Doma's session manager, which the sign-in has started.
    Desktop,
    /// Somebody has signed in on a console.
    Console,
    /// Somebody has signed in over the network. `None` if it came from this computer itself, or nobody knows.
    Ssh(Option<IpAddr>),
    /// A service of the system or of the owner, or whoever started it has ended. Nobody can tell these apart for sure.
    Background,
    /// Something in it can't be read.
    Unknown,
}

/// A process and all that have started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// The process itself first, then the one that has started it, and so on. Never empty. Without what is in [`Chain::end`].
    pub programs: Vec<Program>,
    pub end: End,
    /// Its last process belongs to the systemd that runs the owner's services, and to no program that calls itself that.
    by_systemd: bool,
    /// The same without its group of the kernel, because every program of its user can move it to another one and back.
    below_systemd: bool,
}

/// How many bytes a program may have in message queues, unless somebody has said less. The kernel gives everybody that much.
const UNMARKED: u64 = 819_200;

/// The session manager gives this limit to every program that isn't a part of Doma. Nobody but root can raise it again, and it stays when a
/// program turns into another one with `exec`. So one that has opened a connection, left it to somebody else and turned into
/// `doma-settings` can still be told from the real one. No program misses that last byte.
pub const MARK: u64 = UNMARKED - 1;

/// The same for an app that another program has opened. A terminal like that runs what stands in `~/.bashrc`, and nobody has typed that.
pub const UNASKED: u64 = MARK - 1;

/// A program of Doma gives this limit to itself if it has started outside of the session, see [`session`].
const OUTSIDE: u64 = UNASKED - 1;

#[derive(Clone)]
pub struct Reader {
    proc: PathBuf,
    /// The user namespace that this program is in, as the kernel names it.
    here: Option<PathBuf>,
    /// The folders with the programs of Doma.
    own: Vec<PathBuf>,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new("/proc", of_systems())
    }
}

impl Reader {
    /// `proc` is `/proc`, or another folder in tests. `own` are the folders with the programs of Doma. [`Reader::default`] takes those
    /// of the systems that root has installed here. On a virtual screen, it is the one that its programs come from.
    pub fn new(proc: impl Into<PathBuf>, own: Vec<PathBuf>) -> Reader {
        let proc = proc.into();
        Reader {
            here: fs::read_link(proc.join("self/ns/user")).ok(),
            proc,
            own,
        }
    }

    /// The chain of the process that has this number now. `None` if there is none.
    pub fn of_pid(&self, pid: i32) -> Option<Chain> {
        self.chain(self.program(pid)?)
    }

    /// The chain of this very process, and `None` if its number belongs to another one by now.
    pub fn of(&self, pid: i32, start: u64) -> Option<Chain> {
        self.chain(self.program(pid).filter(|program| program.start == start)?)
    }

    /// The same for a process that somebody holds on to. This is the way without any doubt about the number.
    pub fn of_pidfd(&self, held: BorrowedFd<'_>) -> Option<Chain> {
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).ok()?;
        let number = |info: &str| {
            let line = info.lines().find_map(|line| line.strip_prefix("Pid:"))?;
            line.trim().parse::<i32>().ok().filter(|pid| *pid > 0)
        };
        let chain = self.of_pid(number(&info)?)?;
        // It is -1 once the process has ended.
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).ok()?;
        (number(&info) == Some(chain.programs[0].pid)).then_some(chain)
    }

    /// Whether this process still runs.
    pub fn is_there(&self, (pid, start): (i32, u64)) -> bool {
        self.stat(pid)
            .is_some_and(|stat| stat.start == start && !stat.has_ended())
    }

    /// The installed executable of the outer room that checks what its app starts. Check again even for a room that was known before
    /// the guard restarted: the same process can have changed programs. The mark of an ordinary app launch doesn't matter here.
    pub fn room_supervisor(&self, who: (i32, u64), app: &str) -> Option<PathBuf> {
        let folder = self.folder(who.0);
        let words = read_up_to(&folder.join("cmdline"), LONGEST);
        let mut words = words.split(|&byte| byte == 0).skip(1);
        if words.next()? != b"run"
            || &fs::read_link(folder.join("ns/user")).ok()? != self.here.as_ref()?
        {
            return None;
        }
        // Every option has one value. Ignore the app's own arguments, which can also name an app.
        let mut id = None;
        loop {
            let flag = words.next()?;
            if flag == b"--" {
                break;
            }
            let value = words.next()?;
            if flag == b"--app" {
                id = Some(value);
            }
        }
        if id? != app.as_bytes() {
            return None;
        }
        let status = read::text(&folder.join("status")).ok()?;
        for field in ["TracerPid:", "Seccomp:"] {
            if status
                .lines()
                .find_map(|line| line.strip_prefix(field))?
                .trim()
                != "0"
            {
                return None;
            }
        }
        let environment = read::complete(&folder.join("environ"), WHOLE)?;
        if environment
            .split(|&byte| byte == 0)
            .any(|line| line.starts_with(b"LD_") || line.starts_with(b"DOMA_ROOM"))
        {
            return None;
        }
        let program = self.own_file("doma-room", &folder.join("exe"))?;
        self.is_there(who).then_some(program)
    }

    /// The home folder of an account, from the list of users, which nobody but root can change. It is beside `proc`.
    pub fn home_of(&self, user: u32) -> Option<PathBuf> {
        let list = fs::read_to_string(self.proc.with_file_name("etc/passwd")).ok()?;
        // `sam:x:1000:100:Sam:/home/sam:/bin/bash`
        list.lines().find_map(|line| {
            let words: Vec<&str> = line.split(':').collect();
            let is_it = words.get(2)?.parse() == Ok(user);
            words.get(5).filter(|_| is_it).map(PathBuf::from)
        })
    }

    /// The last part of its group of the kernel: `app-doma-firefox-4123.scope`, or `doma-notifications.service`.
    pub fn unit(&self, pid: i32) -> String {
        let group = fs::read_to_string(self.folder(pid).join("cgroup")).unwrap_or_default();
        let unit = group.trim_end().rsplit('/').next();
        unit.unwrap_or_default().to_owned()
    }

    /// The environment that this process has started with, line by line. What it has changed since then isn't in there. Empty if nobody may
    /// know.
    pub fn environment(&self, pid: i32) -> Vec<String> {
        let text = read_up_to(&self.folder(pid).join("environ"), WHOLE);
        text.split(|byte| *byte == 0)
            .filter(|line| !line.is_empty())
            .map(|line| String::from_utf8_lossy(line).into_owned())
            .collect()
    }

    /// What this process has started and what still runs. Only for a moment, because others can come.
    pub fn children(&self, pid: i32) -> Vec<i32> {
        let tasks = fs::read_dir(self.folder(pid).join("task"))
            .into_iter()
            .flatten();
        let lines = tasks
            .flatten()
            .map(|task| fs::read_to_string(task.path().join("children")).unwrap_or_default());
        lines
            .flat_map(|line| {
                let numbers = line.split_whitespace().filter_map(|pid| pid.parse().ok());
                numbers.collect::<Vec<i32>>()
            })
            .collect()
    }

    fn folder(&self, pid: i32) -> PathBuf {
        self.proc.join(pid.to_string())
    }

    fn stat(&self, pid: i32) -> Option<Stat> {
        Stat::read(&self.folder(pid))
    }

    fn program(&self, pid: i32) -> Option<Program> {
        let folder = self.folder(pid);
        let stat = Stat::read(&folder)?;
        let file = fs::read_link(folder.join("exe")).ok();
        let words = read_up_to(&folder.join("cmdline"), LONGEST);
        let words: Vec<String> = words
            .split(|byte| *byte == 0)
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect();
        let words = match words.split_last() {
            Some((last, rest)) if last.is_empty() => rest.to_vec(),
            _ => words,
        };
        let (kind, name) = kind::of(&stat.name, file.as_deref(), &words);
        let program = Program {
            pid,
            start: stat.start,
            user: user(&folder)?,
            folder: fs::read_link(folder.join("cwd")).ok(),
            file,
            words,
            kind,
            name,
            stat,
            unit: String::new(),
            is_real: false,
            is_at_home: false,
            has_other_tools: false,
            mark: 0,
            is_watched: false,
            // Nobody may know that about a program of somebody else, but root.
            is_elsewhere: fs::read_link(folder.join("ns/user"))
                .is_ok_and(|other| self.here.as_ref().is_some_and(|here| *here != other)),
        };
        let program = if program.name == "doma" || program.name.starts_with("doma-") {
            self.look_closer(program, &folder)
        } else if program.kind == Kind::Terminal {
            Program {
                mark: self.mark(&folder),
                ..program
            }
        } else {
            program
        };
        // Between the first line and this one, the number could have gone to another process.
        self.is_there(program.key()).then_some(program)
    }

    /// What only matters for a part of Doma.
    fn look_closer(&self, program: Program, folder: &Path) -> Program {
        let environment = read_up_to(&folder.join("environ"), WHOLE);
        let mut lines = environment.split(|byte| *byte == 0);
        let is_changed = lines.clone().any(|line| line.starts_with(b"LD_"));
        let has_other_tools = lines.clone().any(|line| line.starts_with(b"DOMA_ROOM"));
        let home = self.home_of(program.user);
        let is_at_home = lines.all(|line| is_usual(line, program.user, home.as_deref()));
        Program {
            unit: self.unit(program.pid),
            is_at_home,
            has_other_tools,
            mark: self.mark(folder),
            is_watched: is_watched(folder),
            is_real: !is_changed
                && !program.is_elsewhere
                && self.own_file(&program.name, &folder.join("exe")).is_some(),
            ..program
        }
    }

    /// Whether this is the very file that Doma has under this name. Everybody can put files into the Nix store, and let their programs
    /// see something else at the same place. So it is the number of the file on the disk that counts, and not what it is called.
    fn own_file(&self, name: &str, file: &Path) -> Option<PathBuf> {
        let number = |file: &Path| fs::metadata(file).ok().map(|file| (file.dev(), file.ino()));
        let running = number(file)?;
        self.own.iter().find_map(|folder| {
            let file = folder.join(name).canonicalize().ok()?;
            let inside = file.with_file_name(format!(".{name}-wrapped"));
            [file, inside]
                .into_iter()
                .find(|file| number(file) == Some(running))
        })
    }

    fn chain(&self, first: Program) -> Option<Chain> {
        let mut programs = vec![first];
        let (mut by_systemd, mut below_systemd) = (false, false);
        let end = loop {
            let last = &programs[programs.len() - 1];
            if programs.len() > DEEPEST {
                break End::Unknown;
            }
            if last.stat.parent <= 1 {
                break End::Background;
            }
            let Some(parent) = self.program(last.stat.parent) else {
                break End::Unknown;
            };
            // As long as it is still its parent, all of the above was about the parent.
            let still = self.stat(last.pid);
            if still.is_none_or(|now| now.start != last.start || now.parent != parent.pid)
                || parent.start > last.start
            {
                // Its parent has just ended, and what was read is about who knows whom.
                break if self.is_there(last.key()) {
                    End::Unknown
                } else {
                    return None;
                };
            }
            if let Some(end) = self.end(&programs, &parent) {
                below_systemd = end == End::Background;
                by_systemd = below_systemd && self.is_the_owners_systemd(&parent);
                break end;
            }
            programs.push(parent);
        };
        let mut chain = Chain {
            programs,
            end,
            by_systemd,
            below_systemd,
        };
        chain.name_projects();
        Some(chain)
    }

    /// What the session manager has lowered. It goes on to everything that this program starts or turns into.
    fn mark(&self, folder: &Path) -> u64 {
        let limits = fs::read_to_string(folder.join("limits")).unwrap_or_default();
        let line = limits
            .lines()
            .find_map(|line| line.strip_prefix("Max msgqueue size"));
        // The second number is the one that nobody can raise again.
        let most = line.and_then(|line| line.split_whitespace().nth(1));
        match most {
            Some("unlimited") => u64::MAX,
            most => most.and_then(|most| most.parse().ok()).unwrap_or(0),
        }
    }

    /// The kernel lets nobody into this group who has been started outside of the owner's services. A program that calls itself systemd, and
    /// whose starter has ended, is in another one.
    fn is_the_owners_systemd(&self, parent: &Program) -> bool {
        let group = fs::read_to_string(self.folder(parent.pid).join("cgroup")).unwrap_or_default();
        let own = format!("/user@{}.service/init.scope", parent.user);
        !parent.is_elsewhere && group.trim_end().ends_with(&own)
    }

    /// Whether the chain ends with this parent, and what it means.
    fn end(&self, below: &[Program], parent: &Program) -> Option<End> {
        if parent.stat.parent == 1 && parent.name == "systemd" {
            return Some(End::Background);
        }
        let last = below.last()?;
        // Nobody but root can start a program as root under a name that it doesn't have. Below it is whoever has signed in.
        if !parent.is_root() || last.is_root() {
            return None;
        }
        match parent.name.as_str() {
            "greetd" if last.name == "doma-session-manager" => Some(End::Desktop),
            "login" => Some(End::Console),
            name if name.starts_with("sshd") => {
                let shell = below.iter().rev().find(|p| !p.name.starts_with("sshd"))?;
                Some(End::Ssh(self.caller_over_ssh(shell)))
            }
            _ => None,
        }
    }

    /// The other computer. sshd says it to the first program that it starts.
    fn caller_over_ssh(&self, program: &Program) -> Option<IpAddr> {
        let folder = self.folder(program.pid);
        let environment = read_up_to(&folder.join("environ"), LONGEST);
        let line = environment
            .split(|byte| *byte == 0)
            .find_map(|line| line.strip_prefix(b"SSH_CONNECTION="))?;
        let line = String::from_utf8_lossy(line);
        let words: Vec<&str> = line.split(' ').collect();
        let (from, to): (IpAddr, IpAddr) =
            (words.first()?.parse().ok()?, words.get(2)?.parse().ok()?);
        // Any program here can sign in to this computer, if the owner's key allows that.
        (!from.to_canonical().is_loopback() && from != to).then_some(from)
    }
}

/// See [`Program::is_watched`].
fn is_watched(folder: &Path) -> bool {
    let status = read::text(&folder.join("status")).unwrap_or_default();
    status.lines().any(|line| {
        let number = line.strip_prefix("Seccomp:");
        let number = number.or_else(|| line.strip_prefix("TracerPid:"));
        number.is_some_and(|number| number.trim() != "0")
    })
}

/// Not whom the folder belongs to: that is root for every program that doesn't want to be looked at. For a program that got the rights
/// of root from its file, it counts who has started it.
fn user(folder: &Path) -> Option<u32> {
    let status = read::text(&folder.join("status")).ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    let users: Vec<u32> = line
        .split_whitespace()
        .filter_map(|user| user.parse().ok())
        .collect();
    let [real, now, ..] = users[..] else {
        return None;
    };
    Some(real.max(now))
}

/// Whether a line of an environment leads to nothing but the desktop, the bus and the folders of this user. With another home folder, a service
/// would take the files there for the owner's, and the protected ones for something else.
fn is_usual(line: &[u8], user: u32, home: Option<&Path>) -> bool {
    let line = String::from_utf8_lossy(line);
    let Some((name, value)) = line.split_once('=') else {
        return true;
    };
    let folder = format!("/run/user/{user}");
    match name {
        "XDG_RUNTIME_DIR" => value == folder,
        "DBUS_SESSION_BUS_ADDRESS" => {
            let rest = value.strip_prefix(&format!("unix:path={folder}/bus"));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(',') && !rest.contains(';'))
        }
        "WAYLAND_DISPLAY" => {
            let private = value.strip_prefix(&format!("{folder}/doma/"));
            let name = private.unwrap_or(value);
            name.starts_with("wayland-") && !name.contains('/')
        }
        "HOME" => home == Some(Path::new(value)),
        "WAYLAND_SOCKET"
        | "DBUS_SYSTEM_BUS_ADDRESS"
        | "DOMA_SCREEN"
        | "DOMA_FOREIGN"
        | "DOMA_PROFILE"
        | "DOMA_STATE" => false,
        _ => true,
    }
}

/// What another process is, for a part of Doma that hears from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fellow {
    /// A window or another part that the session has started. A click in it is a click of the owner.
    Part,
    /// A service of Doma, if it can prove that the connection is its own, see [`Chain::service_of_doma`].
    Service,
    Stranger,
    /// This program itself isn't a part of an installed system, as on a virtual screen. So there is nothing to compare with.
    Unknown,
}

/// What this process is. With `named`, only a part or a service of this name counts.
pub fn fellow(pid: i32, named: Option<&str>) -> Fellow {
    let reader = Reader::default();
    if reader.knows_nobody() {
        return Fellow::Unknown;
    }
    let is_meant =
        |name: Option<&str>| name.is_some_and(|name| named.is_none_or(|one| one == name));
    match reader.of_pid(pid) {
        Some(chain) if is_meant(chain.part_of_doma()) => Fellow::Part,
        Some(chain) if is_meant(chain.service_of_doma()) => Fellow::Service,
        _ => Fellow::Stranger,
    }
}

/// Whether a click in this process is a click of the owner, or nobody can know.
pub fn is_fellow_part(pid: i32, named: Option<&str>) -> bool {
    matches!(fellow(pid, named), Fellow::Part | Fellow::Unknown)
}

/// Whether this process is that service of Doma. **It still has to say something that only the one that was looked at can know,** see
/// [`Fellow::Service`]. Also `true` if this program itself isn't installed, as on a virtual screen, because there is nothing to compare with then. But not
/// if somebody has only started an installed window in an unusual way.
pub fn is_fellow_service(pid: i32, named: &str) -> bool {
    let reader = Reader::default();
    let is_it = |chain: Chain| chain.service_of_doma() == Some(named);
    reader.of_pid(pid).is_some_and(is_it) || reader.is_no_file_of_doma()
}

/// What a program may see of the screen, and of what somebody copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    /// Everything, over each of its connections: a part that the session has started. Also everybody, if this program itself isn't a part of an
    /// installed system, as on a virtual screen. Then there is nothing to compare with.
    Everything,
    /// Everything, but only over a connection that it has proven to be its own, see `doma_desktop::sight`: the portal.
    Proven,
    Nothing,
}

/// What this process may see.
pub fn sight(pid: i32) -> Sight {
    match fellow(pid, None) {
        Fellow::Part | Fellow::Unknown => Sight::Everything,
        Fellow::Service | Fellow::Stranger => match Reader::default().of_pid(pid) {
            Some(chain) => chain.sight(),
            None => Sight::Nothing,
        },
    }
}

const MANAGER: &str = "doma-session-manager";

/// Whether this program builds or installs things. What others have written runs in there, and nobody has called it.
fn builds(program: &Program) -> bool {
    let file = program.file.as_deref().map(kind::file_name);
    let mut names = file.as_deref().into_iter().chain([&*program.name]);
    matches!(program.kind, Kind::Cargo | Kind::BuildScript { .. })
        || names.any(|name| BUILDERS.contains(&name))
}

/// Whoever types in a terminal, runs an app or builds something decides what these do.
fn does_what_others_say(name: &str) -> bool {
    ["doma", "doma-terminal", "doma-room", "doma-cargo"].contains(&name)
        || name.starts_with("doma-build-")
}

/// What people call a part of Doma, by the name from [`Chain::part_of_doma`].
pub fn name_of_part(name: &str) -> &'static str {
    match name {
        "doma-tasks" => "Task Manager",
        "doma-settings" => "Control Panel",
        "doma-services" => "Services",
        "doma-explorer" => "Explorer",
        "doma-installer" => "The installer",
        "doma-printers" => "Printers",
        "doma-keys" => "Doma Keys",
        "doma-loose-keys" => "Keys in your files",
        _ => "Doma",
    }
}

/// Enough for a program whose starter is known, and it lets the owner try another build of Doma.
fn is_in_the_store(program: &Program) -> bool {
    let file = program.file.as_deref();
    file.is_some_and(|file| file.starts_with("/nix/store"))
}

/// Whether this very file is the program of that name in any system that root has installed, also in an earlier one. For a program that a
/// longer one starts, such as Firefox: after an update, that one goes on with what it has begun with.
pub fn is_in_a_system(file: &Path, name: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let number = |file: &Path| {
        fs::metadata(file)
            .ok()
            .map(|about| (about.dev(), about.ino()))
    };
    let own = number(file);
    let mut systems = of_systems().into_iter();
    own.is_some() && systems.any(|programs| number(&programs.join(name)) == own)
}

/// Whether a system that root has installed has this Doma build, such as `/nix/store/…-doma-0.3.0`. Everybody can put another one into the
/// Nix store.
pub fn is_installed(build: &Path) -> bool {
    let of_the_current = fs::read_dir("/run/current-system/specialisation")
        .into_iter()
        .flatten();
    let of_the_current = of_the_current
        .flatten()
        .map(|one| one.path().join("sw/bin"));
    of_systems()
        .into_iter()
        .chain(of_the_current)
        .any(|programs| {
            let link = fs::read_link(programs.join("doma-session-manager"));
            link.is_ok_and(|link| link.starts_with(build.join("bin")))
        })
}

/// The programs in each system that root has installed: the one that runs now, the one that has started, and all that are in the menu
/// before the start. The session can still be of an earlier one after an update.
pub fn of_systems() -> Vec<PathBuf> {
    let installed = read::folder("/nix/var/nix/profiles".as_ref())
        .into_iter()
        .flatten();
    let installed = installed.flatten().filter(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("system-") && name.ends_with("-link")
    });
    ["/run/current-system", "/run/booted-system"]
        .into_iter()
        .map(PathBuf::from)
        .chain(installed.map(|entry| entry.path()))
        .map(|system| system.join("sw/bin"))
        .collect()
}

impl Chain {
    /// The process that this is about.
    pub fn first(&self) -> &Program {
        &self.programs[0]
    }

    /// Whether the owner typed the command of the first process: only shells that wait for somebody are between it and a terminal,
    /// and it has the keyboard there.
    ///
    /// This says who has started whom, and not what these shells have read before. **Ask `Guard::free` in `services/guard` or
    /// `doma_guard::typed_part` if something depends on it.**
    pub fn typed(&self) -> bool {
        self.typed_at(0)
    }

    /// The same for one further up. For `git push`, which starts `ssh`, that is `git`.
    pub fn typed_at(&self, at: usize) -> bool {
        self.typed_in(at).is_some()
    }

    /// The shells between this program and the terminal, the closest first, if the owner has typed it there.
    pub fn typed_in(&self, at: usize) -> Option<&[Program]> {
        let program = self.programs.get(at)?;
        let above = &self.programs[at + 1..];
        let waits = |p: &&Program| matches!(p.kind, Kind::Shell { interactive: true });
        let shells = above.iter().take_while(waits).count();
        let (shells, rest) = above.split_at(shells);
        let on = &program.stat;
        let shell = shells.first().filter(|_| on.terminal != 0)?;
        if self.programs[at..]
            .iter()
            .any(|program| program.is_elsewhere)
        {
            return None;
        }
        // A shell gives every command a job of its own, and the one that somebody waits for has the keyboard. Only what stands in `$(…)` stays
        // in the job of the shell itself, which is the first one in its terminal. A program that has turned into a shell isn't that.
        let is_own_job = on.group != shell.stat.group || on.group == on.session;
        if on.group != on.foreground
            || !is_own_job
            || shells.iter().any(|s| s.stat.terminal != on.terminal)
        {
            return None;
        }
        let is_there = match self.end {
            End::Desktop => {
                matches!(rest, [terminal, manager]
                    if terminal.kind == Kind::Terminal
                        && is_in_the_store(terminal)
                        // The owner has opened it.
                        && terminal.mark >= MARK
                        && is_in_the_store(manager)
                        && manager.name == "doma-session-manager")
            }
            End::Console => rest.is_empty(),
            End::Ssh(from) => from.is_some() && rest.iter().all(|p| p.name.starts_with("sshd")),
            End::Background | End::Unknown => false,
        };
        is_there.then_some(shells)
    }

    /// Who wants something, for the sentence in a question, and the one that a longer permission is for: the outermost program that
    /// isn't a terminal or a shell in it. For `claude › bash › sudo` that is Claude Code. A build script comes first, because it is
    /// mostly somebody else's and nobody has called it.
    pub fn asker(&self) -> &Program {
        let script = |p: &&Program| matches!(p.kind, Kind::BuildScript { .. });
        if let Some(script) = self.programs.iter().find(script) {
            return script;
        }
        let around = |p: &&Program| {
            !matches!(
                p.kind,
                Kind::Terminal | Kind::KeepsShells | Kind::Shell { interactive: true }
            ) && !(p.name == "doma-session-manager" || p.name.starts_with("sshd"))
        };
        // The first process is what it does, and not who wants it.
        let above = &self.programs[1.min(self.programs.len() - 1)..];
        let inside = above.iter().rev().find(around);
        inside
            .or_else(|| above.iter().rev().find(|p| p.kind == Kind::KeepsShells))
            // The session manager starts what others want.
            .unwrap_or(if above[0].name == MANAGER {
                self.first()
            } else {
                &above[0]
            })
    }

    /// `claude › bash › sudo`: from the outermost program to the process itself, without the terminal around it. Clean it before it
    /// is shown.
    pub fn line(&self) -> String {
        let around = |p: &&Program| {
            matches!(p.kind, Kind::Terminal | Kind::Shell { interactive: true })
                || p.name == "doma-session-manager"
                || p.name.starts_with("sshd")
        };
        let mut names: Vec<&str> = self
            .programs
            .iter()
            .rev()
            .skip_while(around)
            .map(|p| p.name.as_str())
            .collect();
        // What somebody typed has only shells around it.
        if names.len() < 2 && self.programs.len() > 1 {
            names.insert(0, &self.programs[1].name);
        }
        names.dedup();
        names.join(" › ")
    }

    /// Whether this program is the first process or has started it, also over others.
    pub fn is_below(&self, key: (i32, u64)) -> bool {
        self.programs.iter().any(|program| program.key() == key)
    }

    /// A permission for "everything it starts" covers this process. What Cargo, npm or `make` start isn't covered, because whoever clicked
    /// meant the program, and not each crate that it builds.
    pub fn is_covered_by(&self, key: (i32, u64)) -> bool {
        let at = self.programs.iter().position(|p| p.key() == key);
        at.is_some_and(|at| !self.programs[..at].iter().any(builds))
    }

    /// The name of the first process, such as `doma-settings`, if it is a real part of Doma's desktop: one of its own files that the
    /// session itself has started, and nobody else. Then a click in it is a click of the owner.
    ///
    /// Not those that do what others tell them: `doma` itself, Terminal, and what runs apps and builds. Not those that systemd has
    /// started either, because everybody can ask it for that. See [`Chain::service_of_doma`].
    pub fn part_of_doma(&self) -> Option<&str> {
        self.part_of_doma_at(0)
    }

    /// The same for one further up. For `sudo`, that is whoever has started it.
    pub fn part_of_doma_at(&self, at: usize) -> Option<&str> {
        let program = self.programs.get(at)?;
        let is_real = |program: &Program| {
            program.is_real && program.mark >= UNMARKED && !does_what_others_say(&program.name)
        };
        let is_started = match &self.programs[at + 1..] {
            // It opens apps for everybody, and what stands behind shortcuts. So what it has started isn't what it wants itself.
            [] => program.name == MANAGER && at == 0,
            [manager] => manager.name == MANAGER && is_real(manager),
            // Even a part of Doma starts programs of strangers now and then.
            _ => false,
        };
        let is_part = self.end == End::Desktop && is_started && is_real(program);
        is_part.then_some(program.name.as_str())
    }

    /// The name of the first process, if it is a program of Doma that systemd has started under its own name, such as
    /// `doma-profile-service`, with the owner's own desktop around it.
    ///
    /// Its parent alone doesn't say that, because systemd also gets what others have started, once these have ended. Such a program has marked
    /// itself before, see [`settle`].
    ///
    /// **This alone is no proof.** Everybody can have systemd start a program that turns into this one later, and that has left a connection to
    /// somebody else. So the program has to say itself which connection is its own, see `doma_guard::prove`.
    pub fn service_of_doma(&self) -> Option<&str> {
        let [program] = &self.programs[..] else {
            return None;
        };
        let is_service = self.by_systemd
            && program.is_real
            && program.is_untouched()
            && program.is_at_home
            && program.unit == format!("{}.service", program.name)
            && !does_what_others_say(&program.name);
        is_service.then_some(program.name.as_str())
    }

    /// The name of the first process, if its file is one of Doma's own. **Everybody may start it,** so this says nothing about who wants something.
    pub fn program_of_doma(&self) -> Option<&str> {
        let program = self.first();
        program.is_real.then_some(program.name.as_str())
    }

    /// Whether the first process is the real `doma-room`, which runs an app in a room, with the tools of the system in it. Everybody may
    /// start it with any app, so this says nothing about what is in the room.
    pub fn is_room_of_doma(&self) -> bool {
        let program = self.first();
        program.name == "doma-room" && program.is_real && !program.has_other_tools
    }

    /// What it may see of the windows, and of what somebody copies: all of it for a part that the session has started, and for the portal, which
    /// asks the owner before it shows that to anybody. systemd starts it, also for the clipboard of a preview (`nix/modules/clipboard.nix`), and it
    /// starts its own dialogs. **For everybody else, a password that somebody copies or looks at would be there for the taking.**
    ///
    /// Everybody can have systemd start the portal, too. So it has to prove its connection, as with [`Chain::service_of_doma`], and what it was
    /// started for has to be one of these three. `doma-portal picture` takes a picture without a question, which only the session may want.
    fn sight(&self) -> Sight {
        const PORTAL: &str = "doma-portal.service";
        let is_portal = |one: &Program, words: &[&str]| {
            let asked = one.words.iter().skip(1).map(String::as_str);
            one.name == "doma-portal"
                && one.is_real
                && one.is_untouched()
                && one.is_at_home
                && asked.eq(words.iter().copied())
        };
        let is_the_portal = match &self.programs[..] {
            [one] if one.unit == PORTAL => is_portal(one, &[]),
            [one] if one.unit == "doma-clipboard.service" => is_portal(one, &["clipboard"]),
            [dialog, one] if one.unit == PORTAL => {
                is_portal(dialog, &["dialog"]) && is_portal(one, &[])
            }
            _ => false,
        };
        if self.part_of_doma().is_some() {
            Sight::Everything
        } else if self.by_systemd && is_the_portal {
            Sight::Proven
        } else {
            Sight::Nothing
        }
    }

    /// The name of the first process, if it is a program of Doma that the owner has typed in a terminal, such as `doma`. This is for a
    /// service that gets a message: [`Chain::typed`] alone is also true for every other program that the owner has typed, and one of
    /// those can send whatever it likes.
    pub fn typed_part_of_doma(&self) -> Option<&str> {
        let program = self.first();
        (program.is_real && self.typed()).then_some(program.name.as_str())
    }

    /// Cargo works in the project, and a build script in the folder of its crate.
    fn name_projects(&mut self) {
        for at in 0..self.programs.len() {
            if !matches!(self.programs[at].kind, Kind::BuildScript { .. }) {
                continue;
            }
            let cargo = self.programs[at..]
                .iter()
                .find(|p| p.kind == Kind::Cargo)
                .and_then(|cargo| cargo.folder.clone());
            let target = self.programs[at].file.as_deref().and_then(built_in);
            let folder = cargo.or(target.map(Path::to_owned));
            let name = folder.as_deref().and_then(Path::file_name);
            let name = name.unwrap_or_default().to_string_lossy().into_owned();
            if let Kind::BuildScript { project, .. } = &mut self.programs[at].kind {
                *project = name;
            }
        }
    }
}

/// The project of `~/shop/target/debug/build/…`.
fn built_in(file: &Path) -> Option<&Path> {
    let mut above = file.ancestors();
    above
        .find(|folder| folder.ends_with("target"))
        .and_then(Path::parent)
}

/// What can still be said of a program that has ended, if somebody has written down which file it was: its kind, and its name for a chain.
/// `short` is what the kernel called it.
pub fn kind_of_file(short: &str, file: &Path) -> (Kind, String) {
    let (mut kind, name) = kind::of(short, Some(file), &[]);
    if let Kind::BuildScript { project, .. } = &mut kind {
        let folder = built_in(file).and_then(Path::file_name);
        *project = folder.unwrap_or_default().to_string_lossy().into_owned();
    }
    (kind, name)
}

/// Holds on to a process, so that its number can't go to another one. `None` if it has ended.
pub fn hold(pid: i32) -> Option<OwnedFd> {
    pidfd_open(Pid::from_raw(pid)?, PidfdFlags::empty()).ok()
}

#[cfg(test)]
mod tests;

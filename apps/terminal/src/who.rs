//! Who runs what is in front of a tab, and on which computer: root, or somebody who signed in to another computer.
//!
//! All of it comes from the kernel. What a program writes about itself, such as its title, counts for nothing here, because
//! a mark that can be wrong is worse than none. Where the kernel can't tell, there is no mark: inside of `tmux`, programs
//! belong to its server and not to the tab, and nobody here sees what happens on the other computer.

use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
};

use crate::{shell, words};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Who {
    /// Nothing special: the person themselves, or somebody else who isn't root.
    #[default]
    Person,
    /// Root of this computer, with the program if it isn't a shell.
    Root(Option<String>),
    /// What is typed goes to this computer. As it was typed, so perhaps with a name before it.
    Away(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub who: Who,
    /// `sudo` or one like it has started nothing yet, as it waits for the password. Nobody hears of it when it does.
    pub asks: bool,
    /// As soon as this one ends, something else may be true.
    pub until: Option<i32>,
}

/// These run something for root or for somebody else. Until they do, they are root themselves, and that isn't what counts.
const GIVE_ROOT: [&str; 7] = [
    "sudo",
    "sudo-rs",
    "su",
    "doas",
    "pkexec",
    "run0",
    "systemd-run",
];
/// These also put another terminal between themselves and what they run.
const BETWEEN: [&str; 2] = ["script", "sshpass"];

/// As deep as terminals are followed into each other.
const DEEPEST: u32 = 4;
/// As many programs are looked at in each. With more, it is a large build, and nobody types there.
const MOST_PROGRAMS: usize = 100;
/// The same for the threads of all of them. A look takes a millisecond or two then, on the thread that draws the window.
const MOST_THREADS: usize = 200;

/// Where the kernel says what runs.
#[derive(Debug, Clone)]
pub struct Facts {
    proc: PathBuf,
    groups: PathBuf,
    /// Files in here go before those of the kernel.
    made_up: Option<PathBuf>,
}

impl Facts {
    /// Those of this computer. A virtual screen has nobody who is root, so what is in a folder there goes first.
    pub fn here() -> Facts {
        let on_a_screen = std::env::var_os("DOMA_SCREEN").filter(|name| !name.is_empty());
        let runtime = on_a_screen.and_then(|_| std::env::var_os("XDG_RUNTIME_DIR"));
        Facts {
            proc: "/proc".into(),
            groups: "/sys/fs/cgroup".into(),
            made_up: runtime.map(|runtime| Path::new(&runtime).join("doma-proc")),
        }
    }

    /// The same, but what is in this folder goes first. For tests.
    pub fn with(made_up: PathBuf) -> Facts {
        Facts {
            made_up: Some(made_up),
            ..Facts::here()
        }
    }

    /// Who is in front of a terminal: `first` was started there, and `front` is the group that has the keyboard.
    pub fn who(&self, first: i32, front: i32) -> Seen {
        let look = Looking {
            facts: self,
            zero_is_root: self.is_first_namespace(),
        };
        let first = look.process(first);
        first.map_or_else(Seen::default, |first| look.at(&first, front, DEEPEST))
    }

    fn read(&self, what: &str) -> io::Result<Vec<u8>> {
        let made_up = self.made_up.as_ref();
        made_up
            .and_then(|folder| fs::read(folder.join(what)).ok())
            .map_or_else(|| fs::read(self.proc.join(what)), Ok)
    }

    fn text(&self, what: &str) -> Option<String> {
        Some(String::from_utf8_lossy(&self.read(what).ok()?).into_owned())
    }

    /// In a namespace of users, number 0 is somebody without any power outside. The kernel already translates those of others, so
    /// this only matters if Terminal itself runs in one.
    fn is_first_namespace(&self) -> bool {
        let map = self.text("self/uid_map").unwrap_or_default();
        map.split_whitespace().eq(["0", "0", "4294967295"])
    }
}

struct Process {
    pid: i32,
    name: String,
    group: i32,
    session: i32,
    /// The group in front of its terminal.
    front: i32,
    threads: u32,
}

struct Looking<'a> {
    facts: &'a Facts,
    zero_is_root: bool,
}

impl Looking<'_> {
    fn at(&self, first: &Process, front: i32, deep: u32) -> Seen {
        let group = self.group(first, front);
        let mut seen = Seen::default();
        for (process, by) in &group {
            let by = by.map(|by: usize| &group[by]);
            let by = by.map(|(process, _)| process.name.as_str());
            let own = self.one(process, by, deep);
            seen.asks |= own.asks;
            // Where the words go is worth more than who carries them there.
            let is_better = match (&seen.who, &own.who) {
                (Who::Person, who) => *who != Who::Person,
                (Who::Root(_), who) => matches!(who, Who::Away(_)),
                (Who::Away(_), _) => false,
            };
            if is_better {
                (seen.who, seen.until) = (own.who, own.until);
            }
        }
        // A shell that waits for a command says so when it gets one. All others may go on without a word.
        if seen.until.is_none() && (group.len() > 1 || front != first.group) {
            seen.until = group.last().map(|(process, _)| process.pid);
        }
        seen
    }

    fn one(&self, process: &Process, by: Option<&str>, deep: u32) -> Seen {
        let gives_root = GIVE_ROOT.contains(&process.name.as_str());
        if gives_root || BETWEEN.contains(&process.name.as_str()) {
            let behind = self.behind(process);
            let asks = gives_root && behind.is_none();
            let behind = behind.filter(|_| deep > 0).map(|child| {
                let front = if child.front > 0 {
                    child.front
                } else {
                    child.group
                };
                self.at(&child, front, deep - 1)
            });
            return behind.unwrap_or(Seen {
                asks,
                ..Seen::default()
            });
        }
        let who = match self.away(process, by) {
            Some(host) => Who::Away(host),
            None if self.is_root(process.pid) => {
                let name = self.name(process);
                Who::Root(Some(name).filter(|name| !shell::is_shell(name)))
            }
            None => return Seen::default(),
        };
        Seen {
            who,
            asks: false,
            until: Some(process.pid),
        }
    }

    /// Everybody in this group, and who of them has started each. `first` or somebody below it has started them all.
    fn group(&self, first: &Process, front: i32) -> Vec<(Process, Option<usize>)> {
        let mut group: Vec<(Process, Option<usize>)> = Vec::new();
        let mut next: VecDeque<(i32, Option<usize>)> = [(first.pid, None)].into();
        let mut threads = MOST_THREADS;
        for _ in 0..MOST_PROGRAMS {
            let Some((pid, by)) = next.pop_front() else {
                break;
            };
            // A group is never larger than a session.
            let process = self.process(pid);
            let Some(process) = process.filter(|own| own.session == first.session) else {
                continue;
            };
            let children = self.children(&process, &mut threads);
            let own = (process.group == front).then_some(group.len());
            if own.is_some() {
                group.push((process, by));
            }
            for child in children.into_iter().rev() {
                match own {
                    // Before all that runs in the background.
                    Some(_) => next.push_front((child, own)),
                    None => next.push_back((child, None)),
                }
            }
        }
        group
    }

    /// What `sudo` and the others run, if that has a terminal of its own.
    fn behind(&self, process: &Process) -> Option<Process> {
        if matches!(process.name.as_str(), "run0" | "systemd-run") {
            return self.in_unit_of(process.pid);
        }
        let children = self.children(process, &mut { MOST_THREADS });
        let children: Vec<Process> = children
            .into_iter()
            .filter_map(|child| self.process(child))
            .collect();
        let other = children
            .iter()
            .position(|child| child.session != process.session);
        // Without one, what it runs is in the same group and found there. Then there is nothing to wait for.
        let at = other.or_else(|| (!children.is_empty()).then_some(0))?;
        children.into_iter().nth(at)
    }

    /// `run0` has systemd start the program, in a unit that is called after its own number.
    fn in_unit_of(&self, pid: i32) -> Option<Process> {
        let own = format!("run-p{pid}-");
        let unit = ["user.slice", "system.slice"].iter().find_map(|slice| {
            let units = fs::read_dir(self.facts.groups.join(slice)).ok()?;
            units.flatten().find(|unit| {
                let name = unit.file_name();
                let name = name.to_string_lossy();
                name.starts_with(&own) && name.ends_with(".service")
            })
        })?;
        let inside = fs::read_to_string(unit.path().join("cgroup.procs")).ok()?;
        let mut inside = inside
            .lines()
            .filter_map(|pid| self.process(pid.parse().ok()?));
        inside.find(|process| process.pid == process.session)
    }

    fn is_root(&self, pid: i32) -> bool {
        // Who somebody really is. `passwd` and `mount` may do as root does for a moment, and are still run by the person.
        let real = || {
            let status = self.facts.text(&format!("{pid}/status"))?;
            let line = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
            number::<u32>(line.split_whitespace().next()?)
        };
        self.zero_is_root && real() == Some(0)
    }

    fn name(&self, process: &Process) -> String {
        let line = self.facts.read(&format!("{}/cmdline", process.pid));
        shell::called(&process.name, &line.unwrap_or_default())
    }

    /// The other computer that this program has the keyboard for.
    fn away(&self, process: &Process, by: Option<&str>) -> Option<String> {
        let read = match process.name.as_str() {
            "ssh" => ssh as fn(&[String]) -> Option<String>,
            "mosh-client" => mosh,
            "et" => eternal,
            _ => return None,
        };
        // Git, `scp` and `rsync` use it as a pipe, and then it reads what they write.
        let from = self.facts.proc.join(format!("{}/fd/0", process.pid));
        let has_keyboard = match fs::read_link(from) {
            Ok(from) => from.starts_with("/dev/pts") || from.starts_with("/dev/tty"),
            // Nobody may ask that about a program of root.
            Err(_) => by.is_none_or(|by| GIVE_ROOT.contains(&by)),
        };
        if !has_keyboard {
            return None;
        }
        let line = self.facts.text(&format!("{}/cmdline", process.pid))?;
        let line: Vec<String> = line.split('\0').skip(1).map(String::from).collect();
        let host = words::plain(&read(&line)?, 60);
        (!host.is_empty()).then_some(host)
    }

    fn process(&self, pid: i32) -> Option<Process> {
        let stat = self.facts.text(&format!("{pid}/stat"))?;
        // A name can have brackets and spaces, too.
        let (name, rest) = stat.split_once('(')?.1.rsplit_once(')')?;
        let rest: Vec<&str> = rest.split_whitespace().collect();
        // It has ended, and nobody has asked how yet.
        if matches!(*rest.first()?, "Z" | "X") {
            return None;
        }
        Some(Process {
            pid,
            // Nix hides some programs behind another one that sets them up.
            name: name
                .strip_prefix('.')
                .and_then(|name| name.strip_suffix("-wrapped"))
                .unwrap_or(name)
                .into(),
            group: number(rest.get(2)?)?,
            session: number(rest.get(3)?)?,
            front: number(rest.get(5)?)?,
            threads: number(rest.get(17)?)?,
        })
    }

    fn children(&self, process: &Process, most: &mut usize) -> Vec<i32> {
        let pid = process.pid;
        let of = |thread: i32| {
            let children = self.facts.text(&format!("{pid}/task/{thread}/children"));
            children.unwrap_or_default()
        };
        let mut all = of(pid);
        // The kernel lists them for the thread that has started them.
        if process.threads > 1 {
            let threads = fs::read_dir(self.facts.proc.join(format!("{pid}/task")));
            for thread in threads.into_iter().flatten().flatten().take(*most) {
                *most -= 1;
                match number(&thread.file_name().to_string_lossy()) {
                    Some(thread) if thread != pid => all += &of(thread),
                    _ => {}
                }
            }
        }
        all.split_whitespace().filter_map(number).collect()
    }
}

fn number<T: FromStr>(text: &str) -> Option<T> {
    text.parse().ok()
}

/// The arguments of `ssh`, as OpenSSH reads them. `None` if nobody gets a shell or runs something there.
fn ssh(line: &[String]) -> Option<String> {
    const WITH_VALUE: &str = "BDEFIJLOPQRSWbceilmopw";
    /// Only a tunnel, or only a question.
    const NOTHING_THERE: &str = "GNOQVW";
    let (mut host, mut user) = (None, None);
    let mut line = line.iter();
    let mut takes_options = true;
    while let Some(argument) = line.next() {
        if argument == "--" && takes_options {
            takes_options = false;
            continue;
        }
        let options = argument.strip_prefix('-').filter(|own| !own.is_empty());
        let Some(options) = options.filter(|_| takes_options) else {
            if host.is_some() || argument.is_empty() {
                // What to run there.
                break;
            }
            host = Some(argument);
            continue;
        };
        for (at, option) in options.char_indices() {
            if NOTHING_THERE.contains(option) {
                return None;
            }
            if WITH_VALUE.contains(option) {
                let rest = &options[at + option.len_utf8()..];
                let value = match rest {
                    "" => line.next().map(String::as_str),
                    rest => Some(rest),
                };
                if option == 'l' {
                    user = value;
                }
                break;
            }
        }
    }
    let host = host?;
    let host = host.strip_prefix("ssh://").unwrap_or(host);
    let host = host.trim_end_matches('/');
    Some(match user {
        Some(user) if !host.contains('@') => format!("{user}@{host}"),
        _ => host.into(),
    })
}

/// `mosh` says in one argument how it was called: `-# --port 60001 ana@server |`.
fn mosh(line: &[String]) -> Option<String> {
    const WITH_VALUE: [&str; 9] = [
        "--client",
        "--server",
        "--predict",
        "--port",
        "--family",
        "--ssh",
        "--bind-server",
        "--experimental-remote-ip",
        "-p",
    ];
    let line = line.first()?.strip_prefix("-# ")?.strip_suffix('|')?;
    first_without_option(line.split_whitespace(), &WITH_VALUE)
}

/// Eternal Terminal.
fn eternal(line: &[String]) -> Option<String> {
    const WITH_VALUE: [&str; 24] = [
        "-u",
        "--username",
        "-p",
        "--port",
        "-c",
        "--command",
        "-t",
        "--tunnel",
        "-r",
        "--reversetunnel",
        "-j",
        "--jumphost",
        "--jport",
        "--jserverfifo",
        "-k",
        "--keepalive",
        "-l",
        "--logdir",
        "--terminal-path",
        "--ssh-socket",
        "--ssh-option",
        "--serverfifo",
        "--disconnect-timeout",
        "--verbose",
    ];
    if line
        .iter()
        .any(|own| matches!(own.as_str(), "-N" | "--no-terminal"))
    {
        return None;
    }
    let named = line.iter().position(|own| own == "--host");
    match named {
        Some(at) => line.get(at + 1).cloned(),
        None => first_without_option(line.iter().map(String::as_str), &WITH_VALUE),
    }
}

fn first_without_option<'a>(
    line: impl Iterator<Item = &'a str>,
    with_value: &[&str],
) -> Option<String> {
    let mut line = line.filter(|own| !own.is_empty());
    while let Some(argument) = line.next() {
        if argument == "--" {
            return line.next().map(String::from);
        }
        if !argument.starts_with('-') {
            return Some(argument.into());
        }
        if with_value.contains(&argument) {
            line.next();
        }
    }
    None
}

#[cfg(test)]
mod tests;

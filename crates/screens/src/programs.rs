//! Programs that `run` starts on a screen. They belong to it: when it goes, they go.

use crate::error::did_you_mean;
use crate::files::open_below;
use crate::screen::{Code, Refusal};
use rustix::event::epoll;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Doma's own apps, which are started by their plain name: `explorer` is the program `doma-explorer`.
pub const OWN_APPS: &[&str] = &[
    "about",
    "builds",
    "mail",
    "calculator",
    "notepad",
    "paint",
    "terminal",
    "confirm",
    "devices",
    "loose-keys",
    "events",
    "printers",
    "services",
    "tasks",
    "taskbar",
    "explorer",
    "greeter",
    "history",
    "installer",
    "keys",
    "known-holes",
    "lock",
    "minesweeper",
    "search",
    "settings",
    "software",
    "solitaire",
    "changes",
    "updates",
    "viewer",
    "snipping",
    "welcome",
];

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub pid: u32,
    /// The name it was started by, such as `explorer`.
    pub name: String,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    /// The last lines it wrote.
    pub last_lines: String,
}

impl Ended {
    /// Anything but an end of its own accord with code 0.
    pub fn crashed(&self) -> bool {
        self.code != Some(0)
    }

    /// `explorer ended with signal 11 (SIGSEGV)`, with its last words.
    pub fn describe(&self) -> String {
        let how = match (self.signal, self.code) {
            (Some(signal), _) => {
                let name = Signal::from_named_raw(signal)
                    .map(|s| format!(" ({s:?})"))
                    .unwrap_or_default();
                format!("was stopped by signal {signal}{name}")
            }
            (None, Some(code)) => format!("ended with code {code}"),
            (None, None) => "ended".into(),
        };
        let last = self.last_lines.trim();
        if last.is_empty() {
            format!("{} {how}.", self.name)
        } else {
            format!("{} {how}. It said last: {last}", self.name)
        }
    }
}

struct Running {
    name: String,
    child: Child,
    pidfd: OwnedFd,
    log: Option<PathBuf>,
}

/// Everything started here and still running. Readable, as a descriptor, when one has ended.
pub struct Programs {
    epoll: OwnedFd,
    running: BTreeMap<u32, Running>,
    logs: Option<PathBuf>,
    count: u32,
}

impl Programs {
    /// With `logs`, each program writes to a file of its own there. Without, its output is dropped.
    pub fn new(logs: Option<PathBuf>) -> io::Result<Programs> {
        Ok(Programs {
            epoll: epoll::create(epoll::CreateFlags::CLOEXEC)?,
            running: BTreeMap::new(),
            logs,
            count: 0,
        })
    }

    /// Starts a program. `environment` is added to that of this process.
    pub fn start(
        &mut self,
        command: &[String],
        environment: &[(String, String)],
    ) -> Result<u32, Refusal> {
        let Some((name, arguments)) = command.split_first() else {
            return Err(Refusal::refused("Name the program to run."));
        };
        let path = environment
            .iter()
            .find(|(key, _)| key == "PATH")
            .map(|(_, value)| OsString::from(value))
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        let program = find_program(name, &path).map_err(|e| Refusal::new(Code::NotFound, e))?;
        self.count += 1;
        let log = self.logs.as_ref().map(|folder| {
            let short = Path::new(name)
                .file_name()
                .map_or("program".into(), |n| n.to_string_lossy().into_owned());
            folder.join(format!("{:02}-{short}.log", self.count))
        });
        let (stdout, stderr) = match &log {
            Some(log) => {
                let file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(log)
                    .map_err(|e| {
                        Refusal::refused(format!("Can't write {}: {e}.", log.display()))
                    })?;
                let second = file.try_clone().map_err(|e| {
                    Refusal::refused(format!("Can't write {}: {e}.", log.display()))
                })?;
                (Stdio::from(file), Stdio::from(second))
            }
            None => (Stdio::null(), Stdio::null()),
        };
        let mut start = Command::new(&program);
        start
            .args(arguments)
            .envs(environment.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            // A group of its own, so that what it starts can be stopped with it.
            .process_group(0);
        // As an app gets it from the session manager. Task Manager tells apps by it.
        let mark = c"/proc/self/oom_score_adj";
        // The compositor keeps some signals to itself. A program that inherited that couldn't be asked to end.
        // SAFETY: only system calls that are allowed between fork and exec, and nothing is allocated.
        unsafe {
            start.pre_exec(move || {
                let file = libc::open(mark.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if file >= 0 {
                    libc::write(file, c"300".as_ptr().cast(), 3);
                    libc::close(file);
                }
                let mut none = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
                libc::sigemptyset(none.as_mut_ptr());
                match libc::sigprocmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut()) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                }
            });
        }
        let mut child = start
            .spawn()
            .map_err(|e| Refusal::refused(format!("Can't start {}: {e}.", program.display())))?;
        let pid = child.id();
        let watched = watch(&self.epoll, pid);
        let pidfd = match watched {
            Ok(pidfd) => pidfd,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Refusal::refused(format!("Can't watch {name}: {error}.")));
            }
        };
        self.running.insert(
            pid,
            Running {
                name: name.clone(),
                child,
                pidfd,
                log,
            },
        );
        Ok(pid)
    }

    /// Programs that have ended since the last call. Doesn't wait.
    pub fn ended(&mut self) -> Vec<Ended> {
        let mut events = Vec::with_capacity(16);
        let now = rustix::time::Timespec::default();
        let mut gone = Vec::new();
        while let Ok(1..) = epoll::wait(
            &self.epoll,
            rustix::buffer::spare_capacity(&mut events),
            Some(&now),
        ) {
            for event in events.drain(..) {
                let pid = event.data.u64() as u32;
                if let Some(mut program) = self.running.remove(&pid) {
                    let _ = epoll::delete(&self.epoll, &program.pidfd);
                    // It has ended, so this doesn't block.
                    let status = program.child.wait().ok();
                    gone.push(Ended {
                        pid,
                        name: program.name,
                        code: status.and_then(|s| s.code()),
                        signal: status.and_then(|s| s.signal()),
                        last_lines: program.log.as_deref().map(last_lines).unwrap_or_default(),
                    });
                }
            }
        }
        gone
    }

    /// Everything that hasn't ended yet, by process.
    pub fn running(&self) -> impl Iterator<Item = (u32, &str)> {
        self.running.iter().map(|(pid, p)| (*pid, p.name.as_str()))
    }
}

impl AsFd for Programs {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

impl Drop for Programs {
    fn drop(&mut self) {
        for program in self.running.values_mut() {
            if let Some(group) = Pid::from_raw(program.child.id().cast_signed()) {
                let _ = kill_process_group(group, Signal::KILL);
            }
            let _ = program.child.kill();
            let _ = program.child.wait();
        }
    }
}

fn watch(epoll: &OwnedFd, pid: u32) -> io::Result<OwnedFd> {
    let raw = Pid::from_raw(pid.cast_signed())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let pidfd = pidfd_open(raw, PidfdFlags::empty())?;
    epoll::add(
        epoll,
        &pidfd,
        epoll::EventData::new_u64(u64::from(pid)),
        epoll::EventFlags::IN,
    )?;
    Ok(pidfd)
}

/// Finds a program the way a shell does. Doma's own apps go by their plain name.
pub fn find_program(name: &str, path: &std::ffi::OsStr) -> Result<PathBuf, String> {
    if name.contains('/') {
        return Ok(PathBuf::from(name));
    }
    let own = OWN_APPS.contains(&name).then(|| format!("doma-{name}"));
    let folders: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|folder| folder.is_absolute())
        .collect();
    for wanted in own.iter().map(String::as_str).chain([name]) {
        for folder in &folders {
            let candidate = folder.join(wanted);
            if fs::metadata(&candidate).is_ok_and(|m| m.is_file() && is_executable(&m)) {
                return Ok(candidate);
            }
        }
    }
    Err(match own {
        Some(own) => format!("The program {own} isn't there. Build it first."),
        None => format!(
            "There is no program \"{name}\".{}",
            did_you_mean(name, OWN_APPS.iter().copied())
        ),
    })
}

fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

/// The end of a log: at most 5 lines and 2000 bytes. Programs in a sandbox can write to that folder, so a link in the
/// place of a log isn't followed: it could lead to any file of the owner's.
pub(crate) fn last_lines(path: &Path) -> String {
    let read = || -> io::Result<Vec<u8>> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(Vec::new());
        };
        let mut file = open_below(folder, Path::new(name))?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(2000)))?;
        let mut end = Vec::new();
        file.take(2000).read_to_end(&mut end)?;
        Ok(end)
    };
    let text = String::from_utf8_lossy(&read().unwrap_or_default()).into_owned();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::event::{PollFd, PollFlags, poll};
    use std::os::unix::fs::PermissionsExt;

    fn command(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    /// Waits for the descriptor, as the server does.
    fn wait_for_end(programs: &mut Programs) -> Ended {
        let limit = rustix::time::Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        let ready = poll(&mut [PollFd::new(&*programs, PollFlags::IN)], Some(&limit)).unwrap();
        assert_eq!(ready, 1, "nothing ended within 20 seconds");
        programs.ended().remove(0)
    }

    #[test]
    fn an_end_is_noticed_with_the_last_words() {
        let logs = tempfile::tempdir().unwrap();
        let mut programs = Programs::new(Some(logs.path().into())).unwrap();
        let pid = programs
            .start(
                &command(&["sh", "-c", "echo out of ideas >&2; exit 3"]),
                &[],
            )
            .unwrap();
        let ended = wait_for_end(&mut programs);
        assert_eq!((ended.pid, ended.code), (pid, Some(3)));
        assert!(ended.crashed());
        assert_eq!(
            ended.describe(),
            "sh ended with code 3. It said last: out of ideas"
        );
        assert_eq!(programs.running().count(), 0);
        assert!(programs.ended().is_empty());
    }

    #[test]
    fn a_signal_is_named() {
        let mut programs = Programs::new(None).unwrap();
        programs
            .start(&command(&["sh", "-c", "kill -SEGV $$"]), &[])
            .unwrap();
        let ended = wait_for_end(&mut programs);
        assert_eq!(ended.signal, Some(11));
        assert!(
            ended.describe().starts_with("sh was stopped by signal 11"),
            "{}",
            ended.describe()
        );
    }

    #[test]
    fn the_environment_of_the_screen_is_added() {
        let logs = tempfile::tempdir().unwrap();
        let mut programs = Programs::new(Some(logs.path().into())).unwrap();
        let environment = [("WAYLAND_DISPLAY".to_owned(), "wayland-doma-0".to_owned())];
        programs
            .start(
                &command(&["sh", "-c", "echo $WAYLAND_DISPLAY; exit 1"]),
                &environment,
            )
            .unwrap();
        assert_eq!(wait_for_end(&mut programs).last_lines, "wayland-doma-0");
    }

    #[test]
    fn own_apps_go_by_their_plain_name() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["doma-explorer", "explorer", "blender"] {
            let file = folder.path().join(name);
            fs::write(&file, "").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(folder.path().join("settings"), "not a program").unwrap();
        let find = |name| find_program(name, folder.path().as_os_str());
        assert_eq!(
            find("explorer").unwrap(),
            folder.path().join("doma-explorer")
        );
        assert_eq!(find("blender").unwrap(), folder.path().join("blender"));
        assert_eq!(
            find("settings").unwrap_err(),
            "The program doma-settings isn't there. Build it first."
        );
        assert_eq!(
            find("explorr").unwrap_err(),
            "There is no program \"explorr\". Did you mean \"explorer\"?"
        );
        // A relative folder in PATH would mean something else in every working folder.
        assert!(find_program("blender", std::ffi::OsStr::new(".:")).is_err());
    }

    #[test]
    fn a_link_in_the_place_of_a_log_isnt_followed() {
        let folder = tempfile::tempdir().unwrap();
        let logs = folder.path().join("logs");
        fs::create_dir(&logs).unwrap();
        fs::write(folder.path().join("secret"), "the owner's").unwrap();
        std::os::unix::fs::symlink("../secret", logs.join("compositor.log")).unwrap();
        assert_eq!(last_lines(&logs.join("compositor.log")), "");
        fs::write(logs.join("real.log"), "one\n\ntwo\n").unwrap();
        assert_eq!(last_lines(&logs.join("real.log")), "one\ntwo");
    }

    #[test]
    fn what_a_program_started_goes_with_it() {
        let logs = tempfile::tempdir().unwrap();
        let mut programs = Programs::new(Some(logs.path().into())).unwrap();
        programs
            .start(&command(&["sh", "-c", "sleep 1000 & echo $!; wait"]), &[])
            .unwrap();
        // The grandchild's number shows up in the log as soon as it is running.
        let log = logs.path().join("01-sh.log");
        let grandchild: u32 = crate::files::wait_for_text(&log).trim().parse().unwrap();
        assert!(crate::Reading::start_of(grandchild).is_some());
        let watch = pidfd_open(
            Pid::from_raw(grandchild.cast_signed()).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        drop(programs);
        let limit = rustix::time::Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        let ready = poll(&mut [PollFd::new(&watch, PollFlags::IN)], Some(&limit)).unwrap();
        assert_eq!(ready, 1, "the grandchild is still running");
    }
}

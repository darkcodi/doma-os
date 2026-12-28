//! Finds the programs that have files open in a folder, and waits until they let go.
//!
//! A program that goes on writing to an open file writes to the original, which nobody sees any more once the copy is
//! mounted over it. The kernel keeps no list of who has what open, so this looks through `/proc`.

use crate::disk::{self, Device, Mounts};
use crate::job::Cancel;
use crate::views::{Origin, Views};
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{FileType, inotify};
use rustix::io::{self, Errno};
use rustix::process::{Pid, PidfdFlags};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{CStr, CString};
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Where to look for open files.
pub struct Target {
    /// Everything in the folder.
    inodes: HashSet<(Device, u64)>,
    /// Only the inode numbers. The list of mapped files names devices in another way than the rest of the kernel.
    numbers: HashSet<u64>,
    /// The path of the folder, with a `/` at the end. For what has no inode in the folder: disk images that the system
    /// uses as a drive, and sockets. `None` once the copy is mounted, because the path then means the copy.
    path: Option<Vec<u8>>,
    /// Where the folder is on its file system. For containers that have it mounted.
    origin: Option<Origin>,
}

impl Target {
    pub fn new(inodes: HashSet<(Device, u64)>, path: Option<Vec<u8>>) -> Self {
        let numbers = inodes.iter().map(|i| i.1).collect();
        let path = path.map(|mut path| {
            path.push(b'/');
            path
        });
        Target {
            inodes,
            numbers,
            path,
            origin: None,
        }
    }

    /// Looks for containers with the folder too.
    pub fn at(mut self, origin: Option<Origin>) -> Self {
        self.origin = origin;
        self
    }

    fn has(&self, inode: &disk::Stat) -> bool {
        self.inodes.contains(&(inode.device, inode.inode))
    }

    fn has_path(&self, path: &[u8]) -> bool {
        self.path.as_ref().is_some_and(|p| path.starts_with(p))
    }
}

/// One way in which a program holds on to a folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    /// An open or mapped file. The path leads to it through `/proc`, so that its closing can be watched. The inode
    /// number is there because a program uses the same path for the next file it opens.
    File(PathBuf, u64),
    /// It works in the folder, as a shell does after `cd`, or has it mounted. The kernel tells nobody when that ends.
    Place,
    /// It is the program that runs. Ends with the process.
    Program,
}

/// A process with something open in the folder.
#[derive(Debug, Clone)]
pub struct Holder {
    pid: Option<Pid>,
    /// For people.
    pub name: String,
    holds: Vec<Hold>,
}

/// Who holds on to the folder, and to which files.
#[derive(Debug, Default)]
pub struct Held {
    pub holders: Vec<Holder>,
    pub inodes: HashSet<(Device, u64)>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.holders.is_empty()
    }

    /// One entry for each process, `name (pid)`, by PID and separated by commas. A name never has a comma or a line break
    /// in it, so each entry is a row. Without a PID, the name stands alone.
    pub fn entries(&self) -> String {
        let mut all: Vec<(Option<i32>, String)> = self
            .holders
            .iter()
            .map(|h| {
                (
                    h.pid.map(|p| p.as_raw_nonzero().get()),
                    h.name.replace([',', '\n', '\r'], " "),
                )
            })
            .collect();
        all.sort_by(|a, b| (a.0.is_none(), &a.0, &a.1).cmp(&(b.0.is_none(), &b.0, &b.1)));
        all.dedup();
        let rows: Vec<String> = all
            .into_iter()
            .map(|(pid, name)| match pid {
                Some(pid) => format!("{name} ({pid})"),
                None => name,
            })
            .collect();
        rows.join(", ")
    }

    /// The programs to close, separated by commas, each one once.
    pub fn names(&self) -> String {
        let names: BTreeSet<&str> = self.holders.iter().map(|h| h.name.as_str()).collect();
        names.into_iter().collect::<Vec<_>>().join(", ")
    }

    fn add(&mut self, pid: Option<Pid>, name: impl FnOnce() -> String, holds: Vec<Hold>) {
        if !holds.is_empty() {
            self.holders.push(Holder {
                pid,
                name: name(),
                holds,
            });
        }
    }
}

/// Looks through all programs, except for this one.
pub fn find(target: &Target) -> io::Result<Held> {
    let proc = open_proc()?;
    let sockets = match &target.path {
        Some(_) => sockets(&proc, target),
        None => HashSet::new(),
    };
    let mut held = Held::default();
    let mut views = target.origin.as_ref().map(Views::new);
    let me = rustix::process::getpid();
    for name in disk::names(&proc)? {
        let Some(pid) = pid_of(&name).filter(|pid| *pid != me) else {
            continue;
        };
        // A program that ends while we look holds nothing any more.
        let Ok(process) = disk::open_folder(&proc, name.to_bytes(), Mounts::Refuse) else {
            continue;
        };
        let mut look = Look {
            target,
            sockets: &sockets,
            pid,
            process: &process,
            holds: BTreeSet::new(),
            inodes: &mut held.inodes,
        };
        look.at_places(&process);
        look.at_files(&process, "fd");
        look.at_mapped();
        look.at_threads();
        if views.as_mut().is_some_and(|views| views.has(&process)) {
            look.holds.insert(Hold::Place);
        }
        let holds = look.holds.into_iter().collect();
        held.add(Some(pid), || program_name(&process), holds);
    }
    if target.path.is_some() {
        for drive in drives(target) {
            held.add(None, || drive, vec![Hold::Place]);
        }
    }
    Ok(held)
}

fn open_proc() -> io::Result<OwnedFd> {
    disk::open_own(std::path::Path::new("/proc"))
}

fn pid_of(name: &CStr) -> Option<Pid> {
    Pid::from_raw(name.to_str().ok()?.parse().ok()?)
}

struct Look<'a> {
    target: &'a Target,
    sockets: &'a HashSet<u64>,
    pid: Pid,
    process: &'a OwnedFd,
    holds: BTreeSet<Hold>,
    inodes: &'a mut HashSet<(Device, u64)>,
}

impl Look<'_> {
    fn at_places(&mut self, task: &OwnedFd) {
        for (link, hold) in [
            (c"cwd", Hold::Place),
            (c"root", Hold::Place),
            (c"exe", Hold::Program),
        ] {
            if disk::stat_held(task, link).is_ok_and(|s| self.target.has(&s)) {
                self.holds.insert(hold);
            }
        }
    }

    /// Open files. `folder` leads there from the process, such as `fd` or `task/12/fd`.
    fn at_files(&mut self, process: &OwnedFd, folder: &str) {
        let Ok(files) = disk::open_folder(process, folder.as_bytes(), Mounts::Refuse) else {
            return;
        };
        for name in disk::names(&files).unwrap_or_default() {
            let Ok(stat) = disk::stat_held(&files, &name) else {
                continue;
            };
            if self.target.has(&stat) {
                self.inodes.insert((stat.device, stat.inode));
            } else if !(stat.kind == FileType::Socket && self.sockets.contains(&stat.inode)) {
                continue;
            }
            let path = format!(
                "/proc/{}/{folder}/{}",
                self.pid.as_raw_nonzero(),
                name.to_string_lossy()
            );
            self.holds.insert(Hold::File(path.into(), stat.inode));
        }
    }

    /// Files that are used as memory. They can be closed and still be written to.
    fn at_mapped(&mut self) {
        let Ok(Some(maps)) = disk::read_whole(self.process, "maps", 256 << 20) else {
            return;
        };
        for line in maps.split(|b| *b == b'\n') {
            // 7f0c…-7f0c… rw-s 00000000 00:2d 1234   /path
            let mut parts = line.split(|b| *b == b' ').filter(|p| !p.is_empty());
            let (Some(range), Some(inode)) = (parts.next(), parts.nth(3)) else {
                continue;
            };
            let number = std::str::from_utf8(inode).ok().and_then(|n| n.parse().ok());
            if !number.is_some_and(|n: u64| n != 0 && self.target.numbers.contains(&n)) {
                continue;
            }
            // The kernel writes the range here with leading zeros and there without.
            let Some(range) = plain_range(range) else {
                continue;
            };
            let path = format!("/proc/{}/map_files/{range}", self.pid.as_raw_nonzero());
            let found = CString::new(path.as_str())
                .map_err(|_| Errno::INVAL)
                .and_then(|path| disk::stat_held(rustix::fs::CWD, &path));
            match found {
                Ok(stat) if self.target.has(&stat) => {
                    self.inodes.insert((stat.device, stat.inode));
                    self.holds.insert(Hold::File(path.into(), stat.inode));
                }
                Ok(_) => {}
                // Not allowed to look closer, which can't happen to root. Better ask once too often.
                Err(Errno::PERM | Errno::ACCESS) => {
                    let device_inode = self
                        .target
                        .inodes
                        .iter()
                        .find(|i| Some(i.1) == number)
                        .copied();
                    self.inodes.extend(device_inode);
                    self.holds.insert(Hold::Place);
                }
                Err(_) => {}
            }
        }
    }

    /// Threads can work in a folder of their own and, rarely, have open files of their own.
    fn at_threads(&mut self) {
        let Ok(tasks) = disk::open_folder(self.process, b"task", Mounts::Refuse) else {
            return;
        };
        let names = disk::names(&tasks).unwrap_or_default();
        for name in names {
            let Some(thread) = pid_of(&name).filter(|t| *t != self.pid) else {
                continue;
            };
            let Ok(task) = disk::open_folder(&tasks, name.to_bytes(), Mounts::Refuse) else {
                continue;
            };
            self.at_places(&task);
            if !shares_files(self.pid, thread) {
                let process = self.process;
                self.at_files(process, &format!("task/{}/fd", thread.as_raw_nonzero()));
            }
        }
    }
}

fn plain_range(range: &[u8]) -> Option<String> {
    let (start, end) = std::str::from_utf8(range).ok()?.split_once('-')?;
    let start = u64::from_str_radix(start, 16).ok()?;
    let end = u64::from_str_radix(end, 16).ok()?;
    Some(format!("{start:x}-{end:x}"))
}

/// Whether a thread uses the same table of open files as its process. Nearly all do, which saves reading it again.
fn shares_files(process: Pid, thread: Pid) -> bool {
    const KCMP_FILES: libc::c_int = 2;
    // SAFETY: kcmp takes five numbers and touches no memory of ours.
    let order = unsafe {
        libc::syscall(
            libc::SYS_kcmp,
            process.as_raw_nonzero().get(),
            thread.as_raw_nonzero().get(),
            KCMP_FILES,
            0,
            0,
        )
    };
    order == 0
}

/// The numbers of the sockets that are bound to a file in the folder.
fn sockets(proc: &OwnedFd, target: &Target) -> HashSet<u64> {
    // `/proc/net` and `/proc/self` are links.
    let list = format!("{}/net/unix", std::process::id());
    let list = disk::read_whole(proc, &list, 256 << 20);
    let Ok(Some(list)) = list else {
        return HashSet::new();
    };
    list.split(|b| *b == b'\n')
        .skip(1)
        .filter_map(|line| {
            // Num RefCount Protocol Flags Type St Inode Path
            let start = line.iter().position(|b| *b == b'/')?;
            if !target.has_path(&line[start..]) {
                return None;
            }
            let inode = line[..start]
                .split(|b| *b == b' ')
                .rfind(|p| !p.is_empty())?;
            std::str::from_utf8(inode).ok()?.parse().ok()
        })
        .collect()
}

/// Disk images in the folder that the system uses as a drive. The kernel has them open, and no program.
fn drives(target: &Target) -> Vec<String> {
    let Ok(blocks) = std::fs::read_dir("/sys/block") else {
        return Vec::new();
    };
    blocks
        .flatten()
        .filter_map(|block| {
            let image = std::fs::read(block.path().join("loop/backing_file")).ok()?;
            let image = image.strip_suffix(b"\n").unwrap_or(&image);
            target.has_path(image).then(|| {
                let name = image.rsplit(|b| *b == b'/').next().unwrap_or(image);
                format!("the drive in {}", clean(&String::from_utf8_lossy(name)))
            })
        })
        .collect()
}

/// What a person calls the program.
fn program_name(process: &OwnedFd) -> String {
    let short = disk::read_whole(process, "comm", 4096)
        .ok()
        .flatten()
        .unwrap_or_default();
    let short = clean(String::from_utf8_lossy(&short).trim_end());
    // The short name ends after 15 letters. The program's file has the whole name, unless it is an interpreter.
    let whole = rustix::fs::readlinkat(process, c"exe", Vec::new())
        .ok()
        .and_then(|path| {
            let path = path.into_string().ok()?;
            let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
            Some(clean(path.rsplit('/').next()?))
        });
    let name = match whole {
        Some(whole) if short.len() >= 15 && whole.starts_with(&short) => whole,
        _ => short,
    };
    // NixOS wraps many programs: `.firefox-wrapped` is Firefox.
    let name = name
        .strip_prefix('.')
        .and_then(|n| n.split_once("-wrapped"))
        .map_or(name.as_str(), |(inner, _)| inner);
    if name.is_empty() {
        "a program".to_string()
    } else {
        name.to_string()
    }
}

/// Programs choose their own names. Nothing in one may confuse a message or a list.
fn clean(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_control() || c == ',' { ' ' } else { c })
        .take(64)
        .collect()
}

/// Everything that somebody has open right now, whoever it is. For the rare moment in which a file in the kept folder
/// is about to be replaced.
pub fn everything_open() -> io::Result<HashSet<(Device, u64)>> {
    let proc = open_proc()?;
    let me = rustix::process::getpid();
    let mut open = HashSet::new();
    for name in disk::names(&proc)? {
        if pid_of(&name).is_none_or(|pid| pid == me) {
            continue;
        }
        let Ok(files) =
            disk::open_folder(&proc, &[name.to_bytes(), b"/fd"].concat(), Mounts::Refuse)
        else {
            continue;
        };
        for file in disk::names(&files).unwrap_or_default() {
            if let Ok(stat) = disk::stat_held(&files, &file)
                && stat.is_file()
            {
                open.insert((stat.device, stat.inode));
            }
        }
    }
    Ok(open)
}

/// Sleeps until something may have changed.
pub struct Watch {
    changes: OwnedFd,
    programs: BTreeMap<i32, OwnedFd>,
    files: BTreeSet<(PathBuf, u64)>,
    /// Some hold ends without any sign, so it has to be looked at again.
    blind: bool,
    last: Instant,
}

/// How a wait ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Woken {
    LookAgain,
    Cancelled,
}

impl Watch {
    pub fn new() -> io::Result<Self> {
        Ok(Watch {
            changes: inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?,
            programs: BTreeMap::new(),
            files: BTreeSet::new(),
            blind: false,
            last: Instant::now(),
        })
    }

    /// Waits until one of these holders may have let go, or until somebody cancels.
    pub fn wait(&mut self, held: &Held, cancel: &Cancel) -> io::Result<Woken> {
        if self.cover(held) {
            // Something new is watched. It may have ended between the look and the watch, so look once more first.
            return Ok(Woken::LookAgain);
        }
        // A busy program closes files all the time. Four looks a second are enough.
        let rest = Duration::from_millis(250).saturating_sub(self.last.elapsed());
        if sleep(&[cancel.as_fd()], Some(rest))? {
            return Ok(Woken::Cancelled);
        }
        let mut wake: Vec<BorrowedFd<'_>> = vec![cancel.as_fd(), self.changes.as_fd()];
        wake.extend(self.programs.values().map(AsFd::as_fd));
        // This runs only while the owner is asked to close something, and never at rest. A terminal that leaves the folder
        // gives no sign at all. For the others, a look now and then makes sure that one missed sign isn't the end of it.
        let most = Duration::from_secs(if self.blind { 1 } else { 30 });
        sleep(&wake, Some(most))?;
        self.drain()?;
        self.last = Instant::now();
        Ok(match cancel.why() {
            Some(_) => Woken::Cancelled,
            None => Woken::LookAgain,
        })
    }

    /// Watches everything that isn't watched yet. Returns whether there was something new.
    fn cover(&mut self, held: &Held) -> bool {
        let mut new = false;
        self.blind = false;
        let mut alive = BTreeSet::new();
        for holder in &held.holders {
            match holder.pid {
                Some(pid) => {
                    alive.insert(pid.as_raw_nonzero().get());
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        self.programs.entry(pid.as_raw_nonzero().get())
                    {
                        match rustix::process::pidfd_open(pid, PidfdFlags::empty()) {
                            Ok(fd) => {
                                entry.insert(fd);
                                new = true;
                            }
                            // Gone already.
                            Err(Errno::SRCH) => new = true,
                            Err(_) => self.blind = true,
                        }
                    }
                }
                None => self.blind = true,
            }
            for hold in &holder.holds {
                match hold {
                    Hold::Program => {}
                    Hold::Place => self.blind = true,
                    Hold::File(path, inode) => {
                        let file = (path.clone(), *inode);
                        if self.files.contains(&file) {
                            continue;
                        }
                        let events = inotify::WatchFlags::CLOSE;
                        match inotify::add_watch(&self.changes, path, events) {
                            Ok(_) => {
                                self.files.insert(file);
                                new = true;
                            }
                            Err(Errno::NOENT) => new = true,
                            // Sockets can't be watched, and the number of watches has a limit.
                            Err(_) => self.blind = true,
                        }
                    }
                }
            }
        }
        // A program that has let go may live on, and must not wake us by ending.
        self.programs.retain(|pid, _| alive.contains(pid));
        new
    }

    fn drain(&mut self) -> io::Result<()> {
        let mut buffer = [MaybeUninit::uninit(); 8192];
        let mut events = inotify::Reader::new(&self.changes, &mut buffer);
        loop {
            match events.next() {
                Ok(_) | Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

/// Sleeps until one of these is readable or the time is up. Returns whether the first one is readable.
fn sleep(wake: &[BorrowedFd<'_>], most: Option<Duration>) -> io::Result<bool> {
    let mut fds: Vec<_> = wake
        .iter()
        .map(|fd| PollFd::from_borrowed_fd(*fd, PollFlags::IN))
        .collect();
    let until = most.map(|m| Instant::now() + m);
    loop {
        let rest = until.map(|u| u.saturating_duration_since(Instant::now()));
        let rest = rest.map(|r| Timespec {
            tv_sec: r.as_secs() as _,
            tv_nsec: r.subsec_nanos().into(),
        });
        match rustix::event::poll(&mut fds, rest.as_ref()) {
            Ok(_) => break,
            Err(Errno::INTR) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(fds[0].revents().contains(PollFlags::IN))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::Why;
    use rustix::fs::OFlags;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Command, Stdio};

    /// A shell that says when it is ready, and does one more thing when told to.
    struct Program {
        child: Child,
        input: Option<ChildStdin>,
    }

    impl Program {
        fn run(script: &str, folder: &std::path::Path) -> Self {
            Program::of("bash".as_ref(), script, folder)
        }
        /// The same with a copy of the shell.
        fn of(shell: &std::ffi::OsStr, script: &str, folder: &std::path::Path) -> Self {
            let mut child = Command::new(shell)
                .args(["-c", script])
                .env("FOLDER", folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            assert_eq!(line, "ready\n");
            let input = child.stdin.take();
            Program { child, input }
        }
        fn go_on(&mut self) {
            writeln!(self.input.as_mut().unwrap()).unwrap();
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn folder() -> (tempfile::TempDir, Target) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("inner")).unwrap();
        fs::write(dir.path().join("inner/file"), "x").unwrap();
        let top = disk::open_own(dir.path()).unwrap();
        let mut inodes = HashSet::new();
        for path in [&b""[..], b"inner", b"inner/file"] {
            let fd = disk::open(&top, path, OFlags::PATH, Mounts::Refuse).unwrap();
            let stat = disk::stat_open(&fd).unwrap();
            inodes.insert((stat.device, stat.inode));
        }
        let path = fs::canonicalize(dir.path()).unwrap();
        use std::os::unix::ffi::OsStrExt;
        let target = Target::new(inodes, Some(path.as_os_str().as_bytes().to_vec()));
        (dir, target)
    }

    #[test]
    fn nobody_is_there() {
        let (_dir, target) = folder();
        let held = find(&target).unwrap();
        assert!(held.is_empty(), "{:?}", held.holders);
    }

    #[test]
    fn our_own_files_dont_count() {
        let (dir, target) = folder();
        let _open = fs::File::open(dir.path().join("inner/file")).unwrap();
        assert!(find(&target).unwrap().is_empty());
    }

    #[test]
    fn finds_open_files_and_places() {
        let (dir, target) = folder();
        for script in [
            r#"exec 7>>"$FOLDER/inner/file"; echo ready; read"#,
            r#"exec 7<"$FOLDER/inner/file"; echo ready; read"#,
            r#"cd "$FOLDER/inner"; echo ready; read"#,
        ] {
            let _program = Program::run(script, dir.path());
            let held = find(&target).unwrap();
            assert_eq!(held.names(), "bash", "{script}");
        }
    }

    #[test]
    fn finds_a_running_program_and_a_mapped_file() {
        let (dir, _) = folder();
        let own = dir.path().join("inner/my-own-program-with-a-name");
        // The shell works under any name. Many of the small programs don't.
        let shell = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|folder| folder.join("bash"))
            .find(|shell| shell.is_file())
            .unwrap();
        // Not by this process: the other tests start programs meanwhile, and those would have the copy open for writing.
        let copied = Command::new("cp").args([&shell, &own]).status().unwrap();
        assert!(copied.success());
        let stat = disk::stat(
            rustix::fs::CWD,
            &CString::new(own.to_str().unwrap()).unwrap(),
        );
        let stat = stat.unwrap();
        let target = Target::new(HashSet::from([(stat.device, stat.inode)]), None);
        let program = Program::of(own.as_os_str(), "echo ready; read", dir.path());
        let held = find(&target).unwrap();
        assert_eq!(held.names(), "my-own-program-with-a-name");
        assert!(held.holders[0].holds.contains(&Hold::Program));
        assert!(held.holders[0].holds.len() > 1, "mapped too: {held:?}");
        drop(program);
        assert!(find(&target).unwrap().is_empty());
    }

    /// The program that listens in the next test: this one, started once more.
    #[test]
    fn listens_if_asked_to() {
        let Some(socket) = std::env::var_os("LISTEN_AT") else {
            return;
        };
        let _socket = std::os::unix::net::UnixListener::bind(socket).unwrap();
        eprintln!("ready");
        std::io::stdin().read_line(&mut String::new()).unwrap();
    }

    #[test]
    fn finds_a_listening_socket() {
        let (dir, target) = folder();
        let program = std::env::current_exe().unwrap();
        let mut child = Command::new(&program)
            .args(["--exact", "--nocapture"])
            .arg("holders::tests::listens_if_asked_to")
            .env("LISTEN_AT", dir.path().join("socket"))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let held = find(&target);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(line, "ready\n");
        let name = program.file_name().unwrap().to_str().unwrap();
        assert_eq!(held.unwrap().names(), name);
    }

    /// Waits with a deadline that only a broken test reaches.
    fn wait_until_free(target: &Target) -> u32 {
        let cancel = Cancel::new().unwrap();
        let mut watch = Watch::new().unwrap();
        let mut looks = 0;
        let start = Instant::now();
        loop {
            let held = find(target).unwrap();
            looks += 1;
            if held.is_empty() {
                return looks;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{held:?}");
            assert_eq!(watch.wait(&held, &cancel).unwrap(), Woken::LookAgain);
        }
    }

    #[test]
    fn wakes_up_when_a_file_is_closed() {
        let (dir, target) = folder();
        let mut program = Program::run(
            r#"exec 7>>"$FOLDER/inner/file"; echo ready; read; exec 7>&-; read"#,
            dir.path(),
        );
        assert!(!find(&target).unwrap().is_empty());
        program.go_on();
        wait_until_free(&target);
        // It let go without ending.
        assert!(program.child.try_wait().unwrap().is_none());
    }

    #[test]
    fn wakes_up_when_a_program_ends_or_leaves() {
        let (dir, target) = folder();
        let mut ends = Program::run(r#"exec 7<"$FOLDER/inner"; echo ready; read"#, dir.path());
        ends.go_on();
        wait_until_free(&target);
        let mut leaves = Program::run(r#"cd "$FOLDER"; echo ready; read; cd /; read"#, dir.path());
        leaves.go_on();
        wait_until_free(&target);
        assert!(leaves.child.try_wait().unwrap().is_none());
    }

    #[test]
    fn can_be_cancelled_while_it_waits() {
        let (dir, target) = folder();
        let _program = Program::run(r#"exec 7<"$FOLDER/inner"; echo ready; read"#, dir.path());
        let cancel = Cancel::new().unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                let mut watch = Watch::new().unwrap();
                loop {
                    let held = find(&target).unwrap();
                    if watch.wait(&held, &cancel).unwrap() == Woken::Cancelled {
                        return;
                    }
                }
            });
            cancel.cancel(Why::Stopped);
            waiting.join().unwrap();
        });
    }

    #[test]
    fn entries_have_pids_in_order_and_no_commas_in_names() {
        let hold = vec![Hold::Place];
        let mut held = Held::default();
        held.add(Pid::from_raw(43123), || "rustc".into(), hold.clone());
        held.add(Pid::from_raw(38219), || "cargo".into(), hold.clone());
        held.add(None, || "odd".into(), hold.clone());
        held.add(Pid::from_raw(50), || "a,b\nc".into(), hold);
        assert_eq!(
            held.entries(),
            "a b c (50), cargo (38219), rustc (43123), odd"
        );
    }

    #[test]
    fn names_are_harmless() {
        assert_eq!(clean("a,b\nc\u{1b}"), "a b c ");
        assert_eq!(clean(&"x".repeat(100)).len(), 64);
        assert_eq!(plain_range(b"00400000-00401000").unwrap(), "400000-401000");
    }
}

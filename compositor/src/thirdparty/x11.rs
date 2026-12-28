//! Older apps speak X11. `xwayland-satellite` is a program that shows their windows as ordinary Wayland windows, so nothing
//! else in here knows about X11.
//!
//! It costs memory, and most people never need it. So the compositor opens the two sockets an X server has, and starts the
//! program when the first app connects. It hands the sockets over, and takes them back when the program ends.
//!
//! **A new desktop closes no X11 app.** Where the app proxy runs, the program is one of its apps: it goes on while the
//! compositor is replaced, and the proxy shows its windows on the next one. A note in the runtime folder tells that one about
//! the program. Without a proxy, the program ends with the compositor.

use std::{
    ffi::{OsStr, OsString},
    io::{self, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        linux::net::SocketAddrExt,
        unix::{
            ffi::OsStrExt,
            fs::{DirBuilderExt, OpenOptionsExt},
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use rustix::{
    net::{SocketAddrUnix, getsockname},
    process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open},
};
use serde::{Deserialize, Serialize};
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};

use crate::{
    options::{Listen, Options},
    state::State,
};

/// The program, as it is found in `PATH`.
pub const PROGRAM: &str = "xwayland-satellite";

/// More X servers than this on one computer mean that something is wrong.
const MOST: u32 = 64;

/// If it ends sooner than this, whoever wanted it is turned away, instead of starting it again and again.
const TOO_SOON: Duration = Duration::from_secs(5);

/// How often a compositor looks whether the X server before is really gone, 20 milliseconds apart.
const TRIES: u32 = 100;

/// Where every X client looks.
const FOLDER: &str = "/tmp";

/// What the session manager calls the socket of the compositor if the app proxy has the one for apps, and what that one is
/// called then. See `HANDOVER.md` there.
const BEHIND: &str = "wayland-direct";
const IN_FRONT: &str = "wayland-doma-0";

/// The number of a display and everything that belongs to it. Removed when it is dropped.
#[derive(Debug)]
struct Place {
    folder: PathBuf,
    number: u32,
    /// Empty if they belong to a server that was there before this compositor.
    sockets: Vec<OwnedFd>,
    files: Vec<PathBuf>,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.remove_files();
    }
}

fn lock_file(folder: &Path, number: u32) -> PathBuf {
    folder.join(format!(".X{number}-lock"))
}

fn socket_file(folder: &Path, number: u32) -> PathBuf {
    folder.join(format!(".X11-unix/X{number}"))
}

impl Place {
    /// Takes the first free number, or the one from `before` if it is free. `folder` is [`FOLDER`].
    fn find(folder: &Path, before: Option<u32>) -> io::Result<Place> {
        let sockets = folder.join(".X11-unix");
        let made = std::fs::DirBuilder::new().mode(0o1777).create(&sockets);
        match made {
            // The mode above is cut by the umask, and other users need this folder, too.
            Ok(()) => rustix::fs::chmod(&sockets, rustix::fs::Mode::from_raw_mode(0o1777))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        for number in before.into_iter().chain(0..MOST) {
            if let Some(place) = Place::take(folder, number)? {
                return Ok(place);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("the display numbers 0 to {} are all taken", MOST - 1),
        ))
    }

    /// `None` if somebody else has this number.
    fn take(folder: &Path, number: u32) -> io::Result<Option<Place>> {
        let lock = lock_file(folder, number);
        if !take_lock(&lock)? {
            return Ok(None);
        }
        let mut place = Place {
            folder: folder.to_owned(),
            number,
            sockets: Vec::new(),
            files: vec![lock],
        };
        let path = socket_file(folder, number);
        let hidden = SocketAddr::from_abstract_name(path.as_os_str().as_encoded_bytes())?;
        // Not every server has a lock. Whoever answers keeps the number, and a socket that nobody listens on was left
        // behind by a server that crashed.
        if UnixStream::connect(&path).is_ok() || UnixStream::connect_addr(&hidden).is_ok() {
            return Ok(None);
        }
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = UnixListener::bind(&path) else {
            return Ok(None);
        };
        place.sockets.push(listener.into());
        place.files.push(path);
        // The other one has no file. Clients try it first, and a sandbox can't hide it.
        let Ok(listener) = UnixListener::bind_addr(&hidden) else {
            return Ok(None);
        };
        place.sockets.push(listener.into());
        for socket in &place.sockets {
            rustix::io::ioctl_fionbio(socket, true)?;
        }
        Ok(Some(place))
    }

    /// The place of a server that is running already.
    fn of_running(folder: &Path, number: u32) -> Place {
        Place {
            folder: folder.to_owned(),
            number,
            sockets: Vec::new(),
            files: vec![lock_file(folder, number), socket_file(folder, number)],
        }
    }

    /// Other X servers ask this process whether the number is still in use.
    fn sign(&self, process: u32) -> io::Result<()> {
        let new = self.folder.join(format!(".tX{}-lock", self.number));
        let _ = std::fs::remove_file(&new);
        write_lock(&new, process)?;
        std::fs::rename(new, lock_file(&self.folder, self.number))
    }

    fn remove_files(&mut self) {
        for file in self.files.drain(..) {
            if let Err(error) = std::fs::remove_file(&file) {
                tracing::debug!("{} is still there: {error}", file.display());
            }
        }
    }
}

/// Fails if there is such a file, also if it is a link.
fn write_lock(path: &Path, process: u32) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o444)
        .open(path)?;
    writeln!(file, "{process:>10}")
}

/// X servers write their process ID into this file, so that two of them never have the same number.
fn take_lock(path: &Path) -> io::Result<bool> {
    for _ in 0..2 {
        match write_lock(path, std::process::id()) {
            Ok(()) => return Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let owner = std::fs::read_to_string(path).unwrap_or_default();
        let owner = owner.trim().parse().ok().and_then(Pid::from_raw);
        let gone = owner.is_some_and(|owner| {
            rustix::process::test_kill_process(owner) == Err(rustix::io::Errno::SRCH)
        });
        // The file of another user stays, and then the next number is tried.
        if !gone || std::fs::remove_file(path).is_err() {
            return Ok(false);
        }
    }
    Ok(false)
}

/// Whether there is such a program that can be started.
fn find_program(name: &Path) -> Option<PathBuf> {
    let is_program = |path: &Path| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    };
    if name.components().count() > 1 {
        return is_program(name).then(|| name.to_owned());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(name))
        .find(|path| is_program(path))
}

/// The app proxy, and what the next compositor has to know about the program.
#[derive(Debug)]
struct Proxy {
    /// Where it listens.
    socket: PathBuf,
    note: PathBuf,
}

impl Proxy {
    /// Whether the session manager has put it between the apps and the socket that it gave to this compositor.
    fn of(wayland: &Listen) -> Option<Proxy> {
        let Listen::Given(socket) = wayland else {
            return None;
        };
        let address = SocketAddrUnix::try_from(getsockname(socket).ok()?).ok()?;
        Proxy::before(Path::new(OsStr::from_bytes(address.path_bytes()?)))
    }

    /// `socket` is the compositor's own one for apps. `None` if apps connect to it directly.
    fn before(socket: &Path) -> Option<Proxy> {
        let folder = socket.parent()?;
        (socket.file_name()? == BEHIND).then_some(Proxy {
            socket: folder.parent()?.join(IN_FRONT),
            note: folder.join("x11.json"),
        })
    }

    fn read(&self) -> Option<Note> {
        serde_json::from_slice(&std::fs::read(&self.note).ok()?).ok()
    }

    fn write(&self, note: &Note) -> io::Result<()> {
        let new = self.note.with_extension("new");
        std::fs::write(&new, serde_json::to_vec(note)?)?;
        std::fs::rename(new, &self.note)
    }

    fn forget(&self) {
        // Usually there is none.
        let _ = std::fs::remove_file(&self.note);
    }
}

/// A program that may outlive this compositor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    display: u32,
    pid: i32,
    /// When it began, as the kernel counts. Another process can get the same number later.
    began: u64,
}

/// `None` if there is no such process any more.
fn began(pid: i32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name of the program comes before this, and may have any letters in it.
    let mut rest = text.rsplit_once(')')?.1.split_whitespace();
    // One that has ended and that nobody has collected yet.
    (rest.next()? != "Z").then_some(())?;
    rest.nth(18)?.parse().ok()
}

impl Note {
    /// Something that can be read once the process has ended. `None` if it has.
    fn running(&self) -> Option<OwnedFd> {
        let process = pidfd_open(Pid::from_raw(self.pid)?, PidfdFlags::NONBLOCK).ok()?;
        (began(self.pid) == Some(self.began)).then_some(process)
    }
}

#[derive(Debug)]
struct Running {
    /// `None` if a compositor before this one has started it.
    child: Option<Child>,
    /// It leads a group of its own, with the real X server in it.
    pid: Pid,
    since: Instant,
}

/// The sockets for X11 apps, and the program behind them.
#[derive(Debug)]
pub struct Satellite {
    program: PathBuf,
    place: Place,
    proxy: Option<Proxy>,
    event_loop: LoopHandle<'static, State>,
    /// Watching the sockets, while the program doesn't run.
    watching: Vec<RegistrationToken>,
    running: Option<Running>,
}

impl Drop for Satellite {
    fn drop(&mut self) {
        for token in self.watching.drain(..) {
            self.event_loop.remove(token);
        }
        let Some(running) = self.running.take() else {
            return;
        };
        if self.proxy.is_some() {
            // It goes on, and so its number stays taken. When the session is over, the proxy goes, and then it ends by itself.
            self.place.files.clear();
        } else if let Some(mut child) = running.child {
            // It ends by itself once its connection is gone. Asking is quicker, and collecting it can't wait long after a kill.
            // All of the group, so that nothing removes the files of this number once they belong to somebody else.
            let _ = kill_process_group(running.pid, Signal::KILL);
            let _ = child.wait();
        }
    }
}

pub(super) fn start(state: &mut State, options: &Options) {
    let Some(name) = &options.satellite else {
        return;
    };
    if options.greeter {
        return;
    }
    let Some(program) = find_program(name) else {
        tracing::info!(
            "Apps for X11 can't be shown, because there is no {}.",
            name.display()
        );
        return;
    };
    let proxy = Proxy::of(&options.wayland);
    let note = proxy.as_ref().and_then(Proxy::read);
    let still_there = note.as_ref().and_then(Note::running);
    let folder = Path::new(FOLDER);
    let pid = note.as_ref().and_then(|note| Pid::from_raw(note.pid));
    let before = note.map(|note| note.display);
    let place = match (before, &still_there) {
        (Some(number), Some(_)) => Place::of_running(folder, number),
        // Apps that are open already have the number from before in their `DISPLAY`.
        _ => match Place::find(folder, before) {
            Ok(place) => place,
            Err(error) => {
                tracing::warn!("Apps for X11 can't be shown: {error}. Check /tmp/.X11-unix.");
                return;
            }
        },
    };
    let mut satellite = Satellite {
        program,
        place,
        proxy,
        event_loop: state.loop_handle.clone(),
        watching: Vec::new(),
        running: None,
    };
    let (Some(process), Some(pid)) = (still_there, pid) else {
        state.thirdparty.x11 = Some(satellite);
        return state.watch_for_x11_apps();
    };
    tracing::info!("The X server of the desktop before goes on");
    satellite.runs(None, pid, process);
    state.thirdparty.x11 = Some(satellite);
}

impl Satellite {
    /// Such as `:1`.
    pub fn display(&self) -> String {
        format!(":{}", self.place.number)
    }

    /// Whether an X server runs at the moment.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Remembers that the program runs, and waits for its end.
    fn runs(&mut self, child: Option<Child>, pid: Pid, process: OwnedFd) {
        self.running = Some(Running {
            child,
            pid,
            since: Instant::now(),
        });
        let source = Generic::new(process, Interest::READ, Mode::Level);
        let watched = self.event_loop.insert_source(source, |_, _, state| {
            state.x11_ended(TRIES);
            Ok(PostAction::Remove)
        });
        if let Err(error) = watched {
            tracing::warn!("Nobody will notice when X11 ends: {error}");
        }
    }

    /// Lets the next compositor find the program, and other X servers see that its number is in use.
    fn write_down(&self, child: &Child) -> io::Result<()> {
        let Some(proxy) = &self.proxy else {
            return Ok(());
        };
        let pid = Pid::from_child(child).as_raw_nonzero().get();
        let Some(began) = began(pid) else {
            // It has ended already, which is noticed in a moment.
            return Ok(());
        };
        self.place.sign(child.id())?;
        proxy.write(&Note {
            display: self.place.number,
            pid,
            began,
        })
    }

    /// The program has ended. From now on, this compositor waits for apps.
    fn take_back(&mut self) -> io::Result<()> {
        let Some(proxy) = &self.proxy else {
            return Ok(());
        };
        proxy.forget();
        if !self.place.sockets.is_empty() {
            return self.place.sign(std::process::id());
        }
        // They were opened by a compositor before this one, and ended with the server.
        self.place.remove_files();
        let taken = Place::take(&self.place.folder, self.place.number)?;
        self.place = taken.ok_or_else(|| io::Error::from(io::ErrorKind::AddrInUse))?;
        Ok(())
    }

    fn spawn(&self, wayland: &OsStr) -> io::Result<Child> {
        let mut command = Command::new(&self.program);
        command.arg(self.display());
        for socket in &self.place.sockets {
            command.arg("-listenfd").arg(socket.as_raw_fd().to_string());
        }
        command
            .env("WAYLAND_DISPLAY", wayland)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            // The session manager ends the whole group of the compositor.
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let numbers: Vec<_> = self.place.sockets.iter().map(AsRawFd::as_raw_fd).collect();
        // SAFETY: between fork and exec, this only makes one system call per socket and one more, which is allowed there. The sockets are
        // open, because the parent holds them until `spawn` returns.
        unsafe {
            command.pre_exec(move || {
                for number in &numbers {
                    let socket = std::os::fd::BorrowedFd::borrow_raw(*number);
                    rustix::io::fcntl_setfd(socket, rustix::io::FdFlags::empty())?;
                }
                crate::on_time::not_for_others();
                Ok(())
            });
        }
        command.spawn()
    }

    /// Turns away everybody who waits, because nobody will answer them.
    fn turn_away(&self) {
        for socket in &self.place.sockets {
            while rustix::net::accept(socket).is_ok() {}
        }
    }
}

impl State {
    /// Starts the program with the first connection.
    fn watch_for_x11_apps(&mut self) {
        let Some(satellite) = &mut self.thirdparty.x11 else {
            return;
        };
        for socket in &satellite.place.sockets {
            let Ok(socket) = socket.as_fd().try_clone_to_owned() else {
                continue;
            };
            let source = Generic::new(socket, Interest::READ, Mode::Level);
            let token = satellite
                .event_loop
                .insert_source(source, |_, _, state: &mut State| {
                    state.start_x11();
                    // `start_x11` has removed the sources, this one included, unless nothing could be started.
                    Ok(PostAction::Continue)
                });
            match token {
                Ok(token) => satellite.watching.push(token),
                Err(error) => tracing::warn!("X11 apps won't be noticed: {error}"),
            }
        }
    }

    fn start_x11(&mut self) {
        let Some(satellite) = &mut self.thirdparty.x11 else {
            return;
        };
        if satellite.running.is_some() {
            return;
        }
        let proxy = satellite.proxy.as_ref();
        let in_front = proxy.map(|proxy| OsString::from(&proxy.socket));
        let Some(wayland) = in_front.or_else(|| self.app_socket.clone()) else {
            return satellite.turn_away();
        };
        let started = satellite.spawn(&wayland).and_then(|child| {
            let pid = Pid::from_child(&child);
            Ok((child, pid, pidfd_open(pid, PidfdFlags::NONBLOCK)?))
        });
        let (child, pid, process) = match started {
            Ok(started) => started,
            Err(error) => {
                tracing::warn!("{} doesn't start: {error}", satellite.program.display());
                return satellite.turn_away();
            }
        };
        tracing::info!(
            "An X11 app wants to connect. Starting {}",
            satellite.program.display()
        );
        for token in satellite.watching.drain(..) {
            satellite.event_loop.remove(token);
        }
        if let Err(error) = satellite.write_down(&child) {
            tracing::warn!("X11 apps will close when the desktop is replaced: {error}");
        }
        satellite.runs(Some(child), pid, process);
    }

    /// `tries`: how often its number may still belong to somebody else.
    fn x11_ended(&mut self, tries: u32) {
        let Some(satellite) = &mut self.thirdparty.x11 else {
            return;
        };
        if let Some(running) = &mut satellite.running {
            // If the program was killed, the real X server beside it ends a moment later. Until then it has the number.
            let _ = kill_process_group(running.pid, Signal::KILL);
            if let Some(mut child) = running.child.take() {
                tracing::info!("The X server has ended: {:?}", child.wait());
            }
            let ended_soon = running.since.elapsed() < TOO_SOON;
            match satellite.take_back() {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AddrInUse && tries > 0 => {
                    let again = satellite.event_loop.insert_source(
                        Timer::from_duration(Duration::from_millis(20)),
                        move |_, _, state| {
                            state.x11_ended(tries - 1);
                            TimeoutAction::Drop
                        },
                    );
                    if again.is_ok() {
                        return;
                    }
                }
                Err(error) => tracing::warn!(
                    "X11 apps can't be shown until the next sign-in: display {} is gone: {error}",
                    satellite.display()
                ),
            }
            satellite.running = None;
            if ended_soon {
                satellite.turn_away();
            }
        }
        self.watch_for_x11_apps();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_server_has_a_number_of_its_own_and_gives_it_back() {
        let folder = tempfile::tempdir().unwrap();
        let one = Place::find(folder.path(), None).unwrap();
        let two = Place::find(folder.path(), None).unwrap();
        assert_ne!(one.number, two.number);
        let lock = folder.path().join(format!(".X{}-lock", one.number));
        let text = std::fs::read_to_string(&lock).unwrap();
        assert_eq!(text.len(), 11, "X servers expect exactly this form");
        assert_eq!(text.trim(), std::process::id().to_string());
        let number = one.number;
        drop(one);
        assert!(!lock.exists());
        assert_eq!(Place::find(folder.path(), None).unwrap().number, number);
        drop(two);
        let sockets = std::fs::read_dir(folder.path().join(".X11-unix")).unwrap();
        assert_eq!(sockets.count(), 0);
    }

    #[test]
    fn a_server_without_a_lock_keeps_its_number() {
        let folder = tempfile::tempdir().unwrap();
        let sockets = folder.path().join(".X11-unix");
        std::fs::create_dir(&sockets).unwrap();
        let somebody = UnixListener::bind(sockets.join("X0")).unwrap();
        // And one that has crashed.
        drop(UnixListener::bind(sockets.join("X1")).unwrap());
        let place = Place::find(folder.path(), None).unwrap();
        assert_eq!(place.number, 1);
        assert!(UnixStream::connect(sockets.join("X0")).is_ok());
        assert!(!folder.path().join(".X0-lock").exists());
        drop((place, somebody));
    }

    #[test]
    fn a_number_from_before_is_taken_again() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Place::find(folder.path(), Some(5)).unwrap().number, 5);
        // The lock of a server is as good as its own, and then the first free one has to do.
        let place = Place::find(folder.path(), None).unwrap();
        place.sign(std::process::id()).unwrap();
        let number = place.number;
        assert_ne!(
            Place::find(folder.path(), Some(number)).unwrap().number,
            number
        );
        let lock = std::fs::read_to_string(lock_file(folder.path(), number)).unwrap();
        assert_eq!(lock.trim(), std::process::id().to_string());
    }

    #[test]
    fn a_program_is_found_by_its_number_and_the_time_it_began() {
        let mut child = Command::new("sleep").arg("600").spawn().unwrap();
        let pid = child.id() as i32;
        let note = Note {
            display: 1,
            pid,
            began: began(pid).unwrap(),
        };
        assert!(note.running().is_some());
        let another = Note {
            began: note.began + 1,
            ..note.clone()
        };
        assert!(
            another.running().is_none(),
            "the number was given out again"
        );
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(note.running().is_none());
    }

    #[test]
    fn the_proxy_is_in_front_only_if_the_compositor_is_behind_it() {
        let proxy = Proxy::before(Path::new("/run/user/1000/doma/wayland-direct")).unwrap();
        assert_eq!(proxy.socket, Path::new("/run/user/1000/wayland-doma-0"));
        assert_eq!(proxy.note, Path::new("/run/user/1000/doma/x11.json"));
        assert!(Proxy::before(Path::new("wayland-doma-0")).is_none());
        assert!(Proxy::before(Path::new("/run/user/1000/wayland-doma-0")).is_none());
    }

    #[test]
    fn a_lock_is_taken_over_only_if_its_owner_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let lock = folder.path().join(".X0-lock");
        let mut child = Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        std::fs::write(&lock, format!("{:>10}\n", child.id())).unwrap();
        assert!(take_lock(&lock).unwrap());
        assert!(!take_lock(&lock).unwrap(), "this process is alive");
        std::fs::remove_file(&lock).unwrap();
        std::fs::write(&lock, "nonsense").unwrap();
        assert!(!take_lock(&lock).unwrap(), "nobody knows whose it is");
    }
}

//! Older apps speak X11. `xwayland-satellite` is a program that shows their windows as ordinary Wayland windows, so nothing
//! else in here knows about X11.
//!
//! It costs memory, and most people never need it. So the compositor opens the two sockets an X server has, and starts the
//! program when the first app connects. It hands the sockets over, and takes them back when the program ends.

use std::{
    ffi::OsStr,
    io::{self, Write},
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        linux::net::SocketAddrExt,
        unix::{
            fs::{DirBuilderExt, OpenOptionsExt},
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use rustix::process::{Pid, PidfdFlags, pidfd_open};
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic,
};

use crate::{options::Options, state::State};

/// The program, as it is found in `PATH`.
pub const PROGRAM: &str = "xwayland-satellite";

/// More X servers than this on one computer mean that something is wrong.
const MOST: u32 = 64;

/// If it ends sooner than this, whoever wanted it is turned away, instead of starting it again and again.
const TOO_SOON: Duration = Duration::from_secs(5);

/// The number of a display and everything that belongs to it. Removed when it is dropped.
#[derive(Debug)]
struct Place {
    number: u32,
    sockets: Vec<OwnedFd>,
    files: Vec<PathBuf>,
}

impl Drop for Place {
    fn drop(&mut self) {
        for file in &self.files {
            if let Err(error) = std::fs::remove_file(file) {
                tracing::debug!("{} is still there: {error}", file.display());
            }
        }
    }
}

impl Place {
    /// Takes the first free number. `folder` is `/tmp`, where every X client looks.
    fn find(folder: &Path) -> io::Result<Place> {
        let sockets = folder.join(".X11-unix");
        let made = std::fs::DirBuilder::new().mode(0o1777).create(&sockets);
        match made {
            // The mode above is cut by the umask, and other users need this folder, too.
            Ok(()) => rustix::fs::chmod(&sockets, rustix::fs::Mode::from_raw_mode(0o1777))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        for number in 0..MOST {
            let lock = folder.join(format!(".X{number}-lock"));
            if !take_lock(&lock)? {
                continue;
            }
            let mut place = Place {
                number,
                sockets: Vec::new(),
                files: vec![lock],
            };
            let path = sockets.join(format!("X{number}"));
            let hidden = SocketAddr::from_abstract_name(path.as_os_str().as_encoded_bytes())?;
            // Not every server has a lock. Whoever answers keeps the number, and a socket that nobody listens on was left
            // behind by a server that crashed.
            if UnixStream::connect(&path).is_ok() || UnixStream::connect_addr(&hidden).is_ok() {
                continue;
            }
            let _ = std::fs::remove_file(&path);
            let Ok(listener) = UnixListener::bind(&path) else {
                continue;
            };
            place.sockets.push(listener.into());
            place.files.push(path);
            // The other one has no file. Clients try it first, and a sandbox can't hide it.
            match UnixListener::bind_addr(&hidden) {
                Ok(listener) => place.sockets.push(listener.into()),
                Err(_) => continue,
            }
            for socket in &place.sockets {
                rustix::io::ioctl_fionbio(socket, true)?;
            }
            return Ok(place);
        }
        Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("the display numbers 0 to {} are all taken", MOST - 1),
        ))
    }
}

/// X servers write their process ID into this file, so that two of them never have the same number.
fn take_lock(path: &Path) -> io::Result<bool> {
    for _ in 0..2 {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(path);
        match file {
            Ok(mut file) => {
                writeln!(file, "{:>10}", std::process::id())?;
                return Ok(true);
            }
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

#[derive(Debug)]
struct Running {
    child: Child,
    since: Instant,
}

/// The sockets for X11 apps, and the program behind them.
#[derive(Debug)]
pub struct Satellite {
    program: PathBuf,
    place: Place,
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
        if let Some(mut running) = self.running.take() {
            // It ends by itself once its connection is gone. Asking is quicker, and collecting it can't wait long after a kill.
            let _ = running.child.kill();
            let _ = running.child.wait();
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
    let place = match Place::find(Path::new("/tmp")) {
        Ok(place) => place,
        Err(error) => {
            tracing::warn!("Apps for X11 can't be shown: {error}. Check /tmp/.X11-unix.");
            return;
        }
    };
    let satellite = Satellite {
        program,
        place,
        event_loop: state.loop_handle.clone(),
        watching: Vec::new(),
        running: None,
    };
    state.thirdparty.x11 = Some(satellite);
    state.watch_for_x11_apps();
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
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let numbers: Vec<_> = self.place.sockets.iter().map(AsRawFd::as_raw_fd).collect();
        // SAFETY: between fork and exec, this only makes one system call per socket, which is allowed there. The sockets are
        // open, because the parent holds them until `spawn` returns.
        unsafe {
            command.pre_exec(move || {
                for number in &numbers {
                    let socket = std::os::fd::BorrowedFd::borrow_raw(*number);
                    rustix::io::fcntl_setfd(socket, rustix::io::FdFlags::empty())?;
                }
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
        let Some(wayland) = &self.app_socket else {
            return satellite.turn_away();
        };
        let started = satellite.spawn(wayland).and_then(|child| {
            let pid = Pid::from_child(&child);
            let ended = pidfd_open(pid, PidfdFlags::NONBLOCK)?;
            Ok((child, ended))
        });
        let (child, ended) = match started {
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
        satellite.running = Some(Running {
            child,
            since: Instant::now(),
        });
        let source = Generic::new(ended, Interest::READ, Mode::Level);
        let watched = satellite.event_loop.insert_source(source, |_, _, state| {
            state.x11_ended();
            Ok(PostAction::Remove)
        });
        if let Err(error) = watched {
            tracing::warn!("Nobody will notice when X11 ends: {error}");
        }
    }

    fn x11_ended(&mut self) {
        let Some(satellite) = &mut self.thirdparty.x11 else {
            return;
        };
        if let Some(mut running) = satellite.running.take() {
            let status = running.child.wait();
            tracing::info!("The X server has ended: {status:?}");
            if running.since.elapsed() < TOO_SOON {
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
        let one = Place::find(folder.path()).unwrap();
        let two = Place::find(folder.path()).unwrap();
        assert_ne!(one.number, two.number);
        let lock = folder.path().join(format!(".X{}-lock", one.number));
        let text = std::fs::read_to_string(&lock).unwrap();
        assert_eq!(text.len(), 11, "X servers expect exactly this form");
        assert_eq!(text.trim(), std::process::id().to_string());
        let number = one.number;
        drop(one);
        assert!(!lock.exists());
        assert_eq!(Place::find(folder.path()).unwrap().number, number);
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
        let place = Place::find(folder.path()).unwrap();
        assert_eq!(place.number, 1);
        assert!(UnixStream::connect(sockets.join("X0")).is_ok());
        assert!(!folder.path().join(".X0-lock").exists());
        drop((place, somebody));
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

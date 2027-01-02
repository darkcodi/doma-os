//! The sockets that apps connect to. The session manager binds them once and keeps them until the session ends, so apps never
//! see them disappear while the desktop is replaced.

use crate::process;
use crate::successor::Luggage;
use anyhow::{Context, Result, bail};
use rustix::event::{PollFd, PollFlags};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use rustix::net::sockopt::socket_cookie;
use serde::{Deserialize, Serialize};
use std::fs::{DirBuilder, File, OpenOptions};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

/// The name in `WAYLAND_DISPLAY` for third-party apps.
pub const DISPLAY: &str = "wayland-doma-0";

/// Connections that may wait while no compositor runs. The kernel's own limit is usually the same.
const WAITING: i32 = 4096;

/// One listening socket at a path.
#[derive(Debug)]
pub struct Listening {
    path: PathBuf,
    listener: UnixListener,
    /// Device and inode of the file, to notice when somebody else has put another one there.
    file: (u64, u64),
    /// Never reopen a carried path. Without the original handle only
    /// ordinary rooms can use this session.
    pin: Option<OwnedFd>,
}

impl Listening {
    fn bind(path: PathBuf) -> Result<Self> {
        match std::fs::symlink_metadata(&path) {
            // Left behind by a session that was cut off. The lock file says that nobody uses it.
            Ok(old) if old.file_type().is_socket() => std::fs::remove_file(&path)
                .with_context(|| format!("{} can't be removed.", path.display()))?,
            Ok(_) => bail!(
                "{} is in the way. It isn't a socket. Move it somewhere else.",
                path.display()
            ),
            Err(_) => {}
        }
        let problem = || format!("The socket {} can't be opened.", path.display());
        let listener = UnixListener::bind(&path).with_context(problem)?;
        let pin = match path.file_name().and_then(|s| s.to_str()) {
            Some("wayland-direct" | "desktop.sock") => open(
                &path,
                OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .ok(),
            _ => None,
        };
        rustix::net::listen(&listener, WAITING).with_context(problem)?;
        listener.set_nonblocking(true).with_context(problem)?;
        let file = std::fs::symlink_metadata(&path).with_context(problem)?;
        Ok(Listening {
            file: (file.dev(), file.ino()),
            pin,
            path,
            listener,
        })
    }

    /// The same socket, in the hands of another session manager.
    fn carried(notes: Carried) -> Result<Self> {
        let problem = || format!("The socket {} is gone.", notes.path.display());
        let listener = process::take(notes.fd).with_context(problem)?;
        Ok(Listening {
            listener: listener.into(),
            path: notes.path,
            file: notes.file,
            pin: None,
        })
    }

    fn notes<'a>(&'a self, luggage: &mut Luggage<'a>) -> Carried {
        Carried {
            path: self.path.clone(),
            fd: luggage.add(&self.listener),
            file: self.file,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn proven(&self) -> Option<BorrowedFd<'_>> {
        let pin = self.pin.as_ref()?;
        let info = rustix::fs::fstat(pin).ok()?;
        (info.st_mode & libc::S_IFMT == libc::S_IFSOCK
            && (info.st_dev, info.st_ino) == self.file
            && self.works())
        .then(|| pin.as_fd())
    }

    /// Whether apps can still reach it. A compositor could have removed the file or shut the socket down for everyone.
    fn works(&self) -> bool {
        let there = std::fs::symlink_metadata(&self.path)
            .is_ok_and(|file| (file.dev(), file.ino()) == self.file);
        let mut poll = [PollFd::new(&self.listener, PollFlags::IN)];
        let now = rustix::event::Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let open = rustix::event::poll(&mut poll, Some(&now)).is_ok()
            && !poll[0]
                .revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL);
        there && open
    }

    fn repair(&mut self) -> Result<()> {
        if !self.works() {
            tracing::warn!("{} was broken and is opened again", self.path.display());
            *self = Listening::bind(self.path.clone())?;
        }
        Ok(())
    }

    fn remove(&self) {
        if std::fs::symlink_metadata(&self.path)
            .is_ok_and(|file| (file.dev(), file.ino()) == self.file)
        {
            // Nothing depends on it. The next session cleans up what is left.
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl AsFd for Listening {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

/// All listening sockets of a session.
#[derive(Debug)]
pub struct Sockets {
    /// `None` before anyone has signed in: there are no apps then.
    pub app: Option<Listening>,
    /// Where the compositor listens while the app proxy has `app`.
    pub direct: Option<Listening>,
    pub shell: Listening,
    pub desktop: Listening,
    /// For `doma screen`, on virtual screens only.
    pub screen: Option<Listening>,
    lock_path: PathBuf,
    /// Held for as long as the session runs.
    _lock: File,
    /// Nothing is left of them when the session ends.
    clears_away: bool,
}

/// Which listeners the compositor inherited. Even a repair by this same
/// session manager makes a different listener.
pub(crate) struct Display {
    compositor: OwnedFd,
    direct: u64,
    desktop: u64,
}

impl Display {
    pub(crate) fn started(sockets: &Sockets, compositor: &OwnedFd) -> Option<Self> {
        Some(Self {
            compositor: compositor.try_clone().ok()?,
            direct: socket_cookie(sockets.direct.as_ref()?).ok()?,
            desktop: socket_cookie(&sockets.desktop).ok()?,
        })
    }

    pub(crate) fn pins<'a>(&'a self, sockets: &'a Sockets) -> Option<[BorrowedFd<'a>; 5]> {
        let direct = sockets.direct.as_ref()?;
        let desktop = &sockets.desktop;
        let mut end = [PollFd::new(&self.compositor, PollFlags::IN)];
        if rustix::event::poll(&mut end, Some(&rustix::event::Timespec::default())).ok()? != 0
            || socket_cookie(direct).ok()? != self.direct
            || socket_cookie(desktop).ok()? != self.desktop
        {
            return None;
        }
        Some([
            self.compositor.as_fd(),
            direct.proven()?,
            desktop.proven()?,
            direct.as_fd(),
            desktop.as_fd(),
        ])
    }
}

/// The sockets of a session as they go to another session manager.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Notes {
    app: Option<Carried>,
    direct: Option<Carried>,
    shell: Option<Carried>,
    desktop: Option<Carried>,
    screen: Option<Carried>,
    lock: RawFd,
    lock_path: PathBuf,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Carried {
    path: PathBuf,
    fd: RawFd,
    file: (u64, u64),
}

/// Which sockets a session needs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Which {
    pub app: bool,
    pub screen: bool,
}

impl Sockets {
    /// Opens the sockets in `runtime`, which is `$XDG_RUNTIME_DIR`.
    pub fn open(runtime: &Path, which: Which) -> Result<Sockets> {
        let folder = std::fs::metadata(runtime).with_context(|| {
            format!(
                "The folder for sockets, {}, isn't there. XDG_RUNTIME_DIR has to name it.",
                runtime.display()
            )
        })?;
        if !folder.is_dir() || folder.uid() != rustix::process::geteuid().as_raw() {
            bail!(
                "{} has to be a folder of your own. XDG_RUNTIME_DIR names the wrong one.",
                runtime.display()
            );
        }
        let lock_path = runtime.join(format!("{DISPLAY}.lock"));
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock_path)
            .with_context(|| format!("{} can't be opened.", lock_path.display()))?;
        if flock(&lock, FlockOperation::NonBlockingLockExclusive).is_err() {
            bail!(
                "Another Doma session is running already. It uses {}.",
                runtime.display()
            );
        }

        let doma = runtime.join("doma");
        make_private_folder(&doma)?;
        let bind = |path: PathBuf| Listening::bind(path);
        Ok(Sockets {
            app: which.app.then(|| bind(runtime.join(DISPLAY))).transpose()?,
            direct: None,
            shell: bind(doma.join("wayland-shell"))?,
            desktop: bind(doma.join("desktop.sock"))?,
            screen: which
                .screen
                .then(|| bind(doma.join("screen.sock")))
                .transpose()?,
            lock_path,
            _lock: lock,
            clears_away: true,
        })
    }

    /// The sockets of the session manager before. They stay as they are, and so does whoever waits there.
    pub fn carried(notes: Notes) -> Result<Sockets> {
        let take = |socket: Option<Carried>| socket.map(Listening::carried).transpose();
        let missing = "The notes name no socket for the parts of the desktop.";
        Ok(Sockets {
            app: take(notes.app)?,
            direct: take(notes.direct)?,
            shell: take(notes.shell)?.context(missing)?,
            desktop: take(notes.desktop)?.context(missing)?,
            screen: take(notes.screen)?,
            _lock: process::take(notes.lock)
                .context("The lock beside the sockets is gone.")?
                .into(),
            lock_path: notes.lock_path,
            clears_away: false,
        })
    }

    /// The session has arrived here, and ends here. Until then, the session manager before could still need them.
    pub fn have_arrived(&mut self) {
        self.clears_away = true;
    }

    pub fn notes<'a>(&'a self, luggage: &mut Luggage<'a>) -> Notes {
        let mut one = |socket: Option<&'a Listening>| socket.map(|socket| socket.notes(luggage));
        Notes {
            app: one(self.app.as_ref()),
            direct: one(self.direct.as_ref()),
            shell: one(Some(&self.shell)),
            desktop: one(Some(&self.desktop)),
            screen: one(self.screen.as_ref()),
            lock: luggage.add(&self._lock),
            lock_path: self.lock_path.clone(),
        }
    }

    /// Makes sure that everything works before another program gets it. `with_proxy`: the app proxy stands between.
    pub fn prepare(&mut self, with_proxy: bool) -> Result<()> {
        if with_proxy && self.direct.is_none() {
            let path = self.shell.path().with_file_name("wayland-direct");
            self.direct = Some(Listening::bind(path)?);
        }
        for socket in [
            self.app.as_mut(),
            self.direct.as_mut(),
            Some(&mut self.shell),
            Some(&mut self.desktop),
            self.screen.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            socket.repair()?;
        }
        Ok(())
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        if !self.clears_away {
            return;
        }
        for socket in [
            self.app.as_ref(),
            self.direct.as_ref(),
            Some(&self.shell),
            Some(&self.desktop),
            self.screen.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            socket.remove();
        }
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

/// Creates a folder that only the owner can look into, or makes an existing one like that.
pub fn make_private_folder(path: &Path) -> Result<()> {
    let problem = || format!("The folder {} can't be created.", path.display());
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(problem)?;
    let folder = std::fs::symlink_metadata(path).with_context(problem)?;
    if !folder.is_dir() || folder.uid() != rustix::process::geteuid().as_raw() {
        bail!("{} has to be a folder of your own.", path.display());
    }
    if folder.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .with_context(problem)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    const ALL: Which = Which {
        app: true,
        screen: true,
    };

    #[test]
    fn only_the_live_compositors_original_direct_and_desktop_listeners_count() {
        use std::os::fd::IntoRawFd;
        use std::process::{Command, Stdio};

        let folder = tempfile::tempdir().unwrap();
        let mut sockets = Sockets::open(folder.path(), ALL).unwrap();
        let own = process::watch(std::process::id()).unwrap();
        assert!(Display::started(&sockets, &own).is_none());
        sockets.prepare(true).unwrap();
        let display = Display::started(&sockets, &own).unwrap();
        let pins = display.pins(&sockets).unwrap();
        for pin in &pins[1..3] {
            assert!(rustix::fs::fcntl_getfl(pin).unwrap().contains(OFlags::PATH));
        }
        let direct = sockets.direct.as_ref().unwrap();
        let carried = Listening::carried(Carried {
            path: direct.path.clone(),
            file: direct.file,
            fd: direct.listener.try_clone().unwrap().into_raw_fd(),
        })
        .unwrap();
        assert!(carried.works());
        assert!(carried.proven().is_none());

        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let end = process::watch(child.id()).unwrap();
        let stopped = Display::started(&sockets, &end).unwrap();
        child.wait().unwrap();
        assert!(stopped.pins(&sockets).is_none());

        let path = direct.path.clone();
        std::fs::remove_file(&path).unwrap();
        let _other = UnixListener::bind(path).unwrap();
        assert!(display.pins(&sockets).is_none());
        sockets.prepare(true).unwrap();
        assert!(display.pins(&sockets).is_none());
        let next = Display::started(&sockets, &own).unwrap();
        assert!(next.pins(&sockets).is_some());
        std::fs::remove_file(sockets.desktop.path()).unwrap();
        assert!(next.pins(&sockets).is_none());
    }

    #[test]
    fn apps_can_connect_before_anyone_accepts() {
        let folder = tempfile::tempdir().unwrap();
        let mut sockets = Sockets::open(folder.path(), ALL).unwrap();
        sockets.prepare(true).unwrap();
        for name in [
            "wayland-doma-0",
            "doma/wayland-shell",
            "doma/wayland-direct",
            "doma/desktop.sock",
            "doma/screen.sock",
        ] {
            let mut app = UnixStream::connect(folder.path().join(name)).unwrap();
            app.write_all(b"hello").unwrap();
        }
        let app = sockets.app.as_ref().unwrap();
        let (mut accepted, _) = app.listener.accept().unwrap();
        let mut text = [0; 5];
        accepted.read_exact(&mut text).unwrap();
        assert_eq!(&text, b"hello");
        let mode = std::fs::metadata(folder.path().join("doma"))
            .unwrap()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn there_is_one_session_per_folder_and_nothing_is_left_of_it() {
        let folder = tempfile::tempdir().unwrap();
        let first = Sockets::open(folder.path(), ALL).unwrap();
        let e = Sockets::open(folder.path(), ALL).unwrap_err().to_string();
        assert!(e.contains("running already"), "{e}");
        // The second one didn't take the sockets of the first away.
        UnixStream::connect(folder.path().join(DISPLAY)).unwrap();
        drop(first);
        let left: Vec<_> = walkdir(folder.path());
        assert_eq!(left, ["doma"]);
        Sockets::open(folder.path(), ALL).unwrap();
    }

    fn walkdir(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_dir() {
                found.extend(walkdir(&entry.path()));
            }
            found.push(entry.file_name().into_string().unwrap());
        }
        found
    }

    #[test]
    fn what_a_dead_session_left_is_cleared_away_but_a_file_isnt() {
        let folder = tempfile::tempdir().unwrap();
        drop(UnixListener::bind(folder.path().join(DISPLAY)).unwrap());
        assert!(UnixStream::connect(folder.path().join(DISPLAY)).is_err());
        drop(Sockets::open(folder.path(), ALL).unwrap());

        std::fs::write(folder.path().join(DISPLAY), "mine").unwrap();
        let e = Sockets::open(folder.path(), ALL).unwrap_err().to_string();
        assert!(e.contains("in the way"), "{e}");
        assert_eq!(
            std::fs::read_to_string(folder.path().join(DISPLAY)).unwrap(),
            "mine"
        );
    }

    #[test]
    fn a_socket_that_a_compositor_broke_is_repaired() {
        let folder = tempfile::tempdir().unwrap();
        let mut sockets = Sockets::open(folder.path(), ALL).unwrap();
        let works = || UnixStream::connect(folder.path().join(DISPLAY)).is_ok();
        std::fs::remove_file(folder.path().join(DISPLAY)).unwrap();
        assert!(!works());
        sockets.prepare(false).unwrap();
        assert!(works());

        rustix::net::shutdown(sockets.app.as_ref().unwrap(), rustix::net::Shutdown::Both).unwrap();
        assert!(!works());
        sockets.prepare(false).unwrap();
        assert!(works());

        // One that works isn't touched, and neither is who waits there.
        let before = sockets.app.as_ref().unwrap().file;
        sockets.prepare(false).unwrap();
        assert_eq!(sockets.app.as_ref().unwrap().file, before);
    }

    #[test]
    fn a_missing_folder_is_explained() {
        let folder = tempfile::tempdir().unwrap();
        let e = Sockets::open(&folder.path().join("no"), ALL)
            .unwrap_err()
            .to_string();
        assert!(e.contains("XDG_RUNTIME_DIR"), "{e}");
    }
}

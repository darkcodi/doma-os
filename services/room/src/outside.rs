//! Programs, links and files that an app opens outside of its room.
//!
//! **Programs that didn't come with the app** aren't in the room. In its `PATH`, a link to `doma-outside` has the name of each, see
//! [`folder`]. That program asks here, and here the owner is asked. After a yes, the program and everything that it needs of the Nix
//! store are brought into the running room, see [`bring`], and `doma-outside` becomes it. So it has the home, the files, the internet
//! and the rights of the app, and can never do more than the app itself.
//!
//! **Links and files** are opened by another app, outside. See [`links`]. The portal asks at the same socket.

pub mod bring;
pub mod folder;
pub mod kinds;
pub mod links;
pub mod words;

use crate::programs::{caller, covers, names};
use crate::{Extras, INSIDE, Room};
use anyhow::{Context, Result};
use doma_permissions::{From, Gate, Request, Verdict};
use links::Links;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Semaphore;
use tokio::task::AbortHandle;
use words::{Reply, Wish};

/// The name of the socket, in [`Room::folder`] and in [`INSIDE`]. The portal connects to the first one.
pub const SOCKET: &str = "open.sock";
/// So many can wait at once. An app that wants more is broken, or wants to break something.
const MOST: usize = 64;
/// How long somebody may take to say what he wants.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// What [`crate::programs`] and this know of each other.
#[derive(Default)]
pub struct Outside {
    /// Programs that the owner has refused in this run, or before it. The one outside isn't offered in their place.
    refused: Mutex<HashSet<String>>,
    brought: Mutex<Brought>,
    /// One after the other. Otherwise somebody would find the folder of a package before anything is in it.
    bringing: tokio::sync::Mutex<()>,
    /// What the app sees as `/`.
    root: Mutex<Option<Arc<OwnedFd>>>,
    serving: Mutex<Option<AbortHandle>>,
}

#[derive(Default)]
struct Brought {
    /// The programs that the owner has allowed, without links, and the names that they were asked for with.
    programs: BTreeMap<PathBuf, BTreeSet<String>>,
    /// What they need.
    paths: HashSet<PathBuf>,
    /// The views of the disk that have a package and all that it needs. An app can have several, if it has rooms of its own.
    views: HashSet<(PathBuf, PathBuf)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for Outside {
    fn drop(&mut self) {
        if let Some(serving) = lock(&self.serving).take() {
            serving.abort();
        }
    }
}

/// Answers `doma-outside` in one room.
pub struct Desk {
    pub state: std::sync::Weak<Outside>,
    pub gate: Arc<dyn Gate>,
    /// What people call the app.
    pub name: String,
    /// The folders of the owner's `PATH`.
    pub path: Vec<PathBuf>,
    /// The program `doma-room-bring`.
    pub bring: PathBuf,
    /// What is in the store of the room anyway.
    pub known: HashSet<PathBuf>,
    pub links: Arc<Links>,
}

impl Outside {
    pub(crate) async fn open(
        room: &Arc<Room>,
        refused: BTreeSet<String>,
        openers: &[PathBuf],
        extras: &mut Extras,
    ) -> Result<Arc<Outside>> {
        let own = doma_beside::program()?;
        let stub = own.with_file_name("doma-outside");
        let bring = own.with_file_name("doma-room-bring");
        let path = host_path();

        let inside = extras.program(&stub);
        let (list, cache) = (path.clone(), room.runtime.join("doma/outside"));
        let folder = tokio::task::spawn_blocking(move || {
            folder::links(&list, &kinds::data(), &cache, &inside)
        })
        .await??;
        let place = Path::new(INSIDE).join("outside");
        // `XDG_DATA_DIRS` ends there.
        let apps = Path::new(INSIDE).join("share/applications");
        extras.read(folder.join("share/applications"), apps);
        extras.read(folder, &place);
        extras.path.push(place.join("first"));
        extras.path_last.push(place.join("last"));
        // Wrappers of Nix put the app's own first, whatever `PATH` was before.
        for opener in openers {
            extras.read(&stub, opener);
        }

        let listener = bind_socket(room, extras)?;
        let outside = Arc::new(Outside::default());
        lock(&outside.refused).extend(refused);
        let all = room.closure.own.iter().chain(&room.closure.system);
        let desk = Desk {
            state: Arc::downgrade(&outside),
            gate: room.gate.clone(),
            name: room.name.clone(),
            path,
            bring,
            known: all.cloned().collect(),
            links: Arc::new(links_for(room, false)),
        };
        outside.serve(listener, desk);
        Ok(outside)
    }

    /// Link openers only, for a room that allows everything (`bubble::everything`). Routes `xdg-open`, `gio open` and `gtk-launch` out
    /// to the session manager on the host, so target apps start outside of this room's user and PID namespaces.
    pub(crate) async fn open_links(room: &Arc<Room>, extras: &mut Extras) -> Result<Arc<Outside>> {
        let own = doma_beside::program()?;
        let stub = own.with_file_name("doma-outside");
        let path = host_path();

        let inside = extras.program(&stub);
        let openers_dir = room.folder.join("openers");
        folder::openers(&openers_dir, &inside)?;
        let place = Path::new(INSIDE).join("openers");
        extras.read(&openers_dir, &place);
        extras.path.push(place);
        let (closure_own, trees, app) = (
            room.closure.own.clone(),
            room.trees.clone(),
            room.app.clone(),
        );
        let openers = tokio::task::spawn_blocking(move || {
            let roots = covers::roots(&closure_own, &trees, &app);
            covers::all_openers(&roots, &path)
        })
        .await?;
        for opener in openers {
            extras.read(&stub, opener);
        }

        let listener = bind_socket(room, extras)?;
        let outside = Arc::new(Outside::default());
        let desk = Desk {
            state: Arc::downgrade(&outside),
            gate: room.gate.clone(),
            name: room.name.clone(),
            path: Vec::new(),
            bring: PathBuf::new(),
            known: HashSet::new(),
            links: Arc::new(links_for(room, true)),
        };
        outside.serve(listener, desk);
        Ok(outside)
    }

    /// Answers at this socket until the room ends.
    pub fn serve(&self, listener: UnixListener, desk: Desk) {
        let serving = tokio::spawn(serve(listener, Arc::new(desk)));
        *lock(&self.serving) = Some(serving.abort_handle());
    }

    /// The owner doesn't want this program of the app.
    pub(crate) fn refuse(&self, name: &str) {
        lock(&self.refused).insert(name.into());
    }

    pub(crate) fn sees(&self, root: OwnedFd) {
        *lock(&self.root) = Some(Arc::new(root));
    }

    /// Whether a program was brought into the room, and under which name the owner has allowed it, if it is one of those.
    pub fn brought(&self, real: &Path, called: &Path) -> Option<Option<String>> {
        let brought = lock(&self.brought);
        let names = brought.programs.get(real);
        let is_there =
            || crate::store::item(real).is_some_and(|item| brought.paths.contains(&item));
        if names.is_none() && !is_there() {
            return None;
        }
        let called = called.file_name().unwrap_or_default().to_string_lossy();
        let name = names.and_then(|names| names.get(called.as_ref()).or_else(|| names.first()));
        Some(name.cloned())
    }
}

fn host_path() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .collect()
}

fn bind_socket(room: &Room, extras: &mut Extras) -> Result<UnixListener> {
    let socket = room.folder.join(SOCKET);
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("The socket {} can't be made", socket.display()))?;
    extras.write(&socket, Path::new(INSIDE).join(SOCKET));
    Ok(listener)
}

fn links_for(room: &Arc<Room>, everything: bool) -> Links {
    let bus = room.bus.clone();
    Links {
        app: room.app.clone(),
        name: room.name.clone(),
        gate: room.gate.clone(),
        apps: Arc::new(kinds::Installed),
        open: Arc::new(move |app, files, token| {
            let bus = bus.clone();
            Box::pin(async move { open_outside(&bus, &app, &files, &token).await })
        }),
        places: if everything {
            Vec::new()
        } else {
            vec![
                ("/nix/store".into(), "/nix/store".into()),
                ("/run/media".into(), "/run/media".into()),
            ]
        },
        home: room.home.clone(),
        own_home: room.own_home.clone(),
        copies: room.runtime.join("doma/opened"),
        copied: Default::default(),
        everything,
    }
}

async fn open_outside(
    bus: &zbus::Connection,
    app: &str,
    files: &[String],
    token: &str,
) -> std::result::Result<(), String> {
    let session = doma_bus::SessionProxy::new(bus);
    let session = session.await.map_err(|e| e.to_string())?;
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let opened = session.open(app, &files, token).await;
    opened.map(drop).map_err(|e| match e {
        zbus::Error::MethodError(_, Some(why), _) => why,
        e => e.to_string(),
    })
}

async fn serve(listener: UnixListener, desk: Arc<Desk>) {
    let places = Arc::new(Semaphore::new(MOST));
    loop {
        let place = places.clone().acquire_owned().await;
        let line = match listener.accept().await {
            Ok((line, _)) => line,
            Err(e) => {
                tracing::error!("Programs from outside can't be started any more: {e}");
                return;
            }
        };
        let desk = desk.clone();
        tokio::spawn(async move {
            let _place = place;
            if let Err(e) = desk.answer(line).await {
                tracing::debug!("somebody in the room has hung up: {e}");
            }
        });
    }
}

impl Desk {
    async fn answer(&self, mut line: UnixStream) -> std::io::Result<()> {
        let wish = tokio::time::timeout(PATIENCE, read(&mut line)).await??;
        let pid = line.peer_cred()?.pid().and_then(|pid| pid.try_into().ok());
        let (mut from, mut to) = line.split();
        let mut byte = [0];
        // Whoever has asked may be gone before the owner has answered. Then the question goes, too.
        let reply = tokio::select! {
            reply = self.wish(wish, pid) => reply,
            _ = from.read(&mut byte) => return Ok(()),
        };
        let mut text = Vec::new();
        reply.write(&mut text)?;
        to.write_all(&text).await
    }

    async fn wish(&self, wish: Wish, pid: Option<u32>) -> Reply {
        match wish {
            Wish::Start { name, arguments } => self.start(name, arguments, pid).await,
            Wish::Open {
                with,
                folder,
                target,
                token,
            } => {
                let root = self.root_of(pid);
                let room = self
                    .state
                    .upgrade()
                    .and_then(|state| lock(&state.root).clone());
                let links = self.links.clone();
                let opened = links
                    .open(&with, &folder, &target, &token, root, room)
                    .await;
                match opened {
                    Ok(()) => Reply::Done,
                    Err(why) => Reply::No(why),
                }
            }
        }
    }

    /// What the caller sees as `/`. The portal is outside of the room and asks for somebody in there.
    fn root_of(&self, pid: Option<u32>) -> Option<Arc<OwnedFd>> {
        let view = |pid: &str| std::fs::read_link(format!("/proc/{pid}/ns/mnt")).ok();
        let is_outside = pid.is_none_or(|pid| view(&pid.to_string()) == view("self"));
        match pid.filter(|_| !is_outside || self.links.everything) {
            Some(pid) => caller::root(pid).ok().map(Arc::new),
            None => lock(&self.state.upgrade()?.root).clone(),
        }
    }

    async fn start(&self, name: String, arguments: Vec<String>, pid: Option<u32>) -> Reply {
        let missing = || Reply::Missing("There is no such program.".into());
        let (Some(program), Some(state), Some(pid)) =
            (folder::find(&self.path, &name), self.state.upgrade(), pid)
        else {
            return missing();
        };
        let no = || Reply::No(format!("{} may not start it.", self.name));
        if lock(&state.refused).contains(&name) {
            return no();
        }
        let mut command = vec![name.clone()];
        command.extend(arguments);
        let request = Request::Program {
            program: names::clean(&name),
            from: From::YourApps,
            command: names::command(&command),
        };
        let verdict = self.gate.may(request).await;
        if !matches!(verdict, Verdict::Yes | Verdict::EmptyFolder) {
            return no();
        }
        match self.fetch(&state, &name, &program, pid).await {
            Ok(()) => Reply::Go(program.to_string_lossy().into_owned()),
            Err(e) => {
                tracing::error!(
                    "{name} can't be brought into the room of {}: {e:#}",
                    self.name
                );
                Reply::No("It can't be brought to this app.".into())
            }
        }
    }

    /// The program and what it needs, into the view of the disk that the caller has.
    async fn fetch(&self, state: &Outside, name: &str, program: &Path, pid: u32) -> Result<()> {
        let real = program.canonicalize()?;
        let view = std::fs::read_link(format!("/proc/{pid}/ns/mnt"))?;
        let done = (view, program.to_owned());
        let _alone = state.bringing.lock().await;
        let is_done = lock(&state.brought).views.contains(&done);
        if !is_done {
            let wanted = program.to_owned();
            let all = tokio::task::spawn_blocking(move || crate::store::closure_of(&[wanted]));
            let all = all.await??;
            // A number can belong to another process by now. All that this one gets is something to read that everybody may.
            let mut bring = tokio::process::Command::new(&self.bring);
            bring.arg(pid.to_string()).args(&all).kill_on_drop(true);
            let output = bring.output().await;
            let output = output.with_context(|| format!("{} can't start", self.bring.display()))?;
            if !output.status.success() {
                let why = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                anyhow::bail!("{why}");
            }
            let mut brought = lock(&state.brought);
            let new = all.into_iter().filter(|path| !self.known.contains(path));
            brought.paths.extend(new);
            brought.views.insert(done);
        }
        let mut brought = lock(&state.brought);
        let names = brought.programs.entry(real).or_default();
        names.insert(name.into());
        Ok(())
    }
}

async fn read(line: &mut UnixStream) -> std::io::Result<Wish> {
    let mut length = [0; 4];
    line.read_exact(&mut length).await?;
    let size = u32::from_le_bytes(length) as usize;
    if size > words::LONGEST {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut all = length.to_vec();
    all.resize(4 + size, 0);
    line.read_exact(&mut all[4..]).await?;
    Wish::read(&mut all.as_slice())
}

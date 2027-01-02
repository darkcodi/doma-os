//! `doma-room run`: asks whether the app may start, makes its room, and stays until the last program in there has ended.

use crate::bubble::{self, Outside, Tree};
use crate::etc::{self, Person, System};
use crate::gate::{Held, RoomGate};
use crate::inside::{FromRoom, Start, ToRoom};
use crate::lines::{self, Lines};
use crate::stage::{self, Made, Order};
use crate::{Extras, INSIDE, Room, bus, guarded, programs, sound, store, wayland, x11};
use anyhow::{Context, Result, anyhow, bail};
use doma_bus::PermissionsProxy;
use doma_guard::files::InRoom;
use doma_permissions::{FileRule, Kind, Level, May, Source, Started, written};
use rustix::fs::{FlockOperation, flock};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream as Socket;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream, unix::OwnedWriteHalf};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;

/// How long the kernel may take to make a room. Nobody is asked anything meanwhile.
const MADE_WITHIN: Duration = Duration::from_secs(30);
/// What a program leaves behind has so long to open a window, for example because the app starts itself again.
const LEFT_BEHIND: Duration = Duration::from_secs(5);
/// A program that ends so soon was only there to start the app, which can take a while on a slow computer.
const STARTER: Duration = Duration::from_secs(30);

/// The command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    pub app: String,
    pub name: String,
    pub icon: String,
    pub source: Option<Source>,
    /// What the owner opens with it.
    pub files: Vec<PathBuf>,
    /// The package that the app is from. Otherwise, it is the one with the program.
    pub package: Option<PathBuf>,
    pub root: Option<PathBuf>,
    pub app_dir: Option<PathBuf>,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
}

impl Wanted {
    /// Everything after `run`.
    pub fn read(mut words: impl Iterator<Item = OsString>) -> Result<Wanted> {
        let mut wanted = Wanted::default();
        while let Some(word) = words.next() {
            if word == "--" {
                wanted.program = words
                    .next()
                    .context("There is no program after --.")?
                    .into();
                wanted.arguments = words.collect();
                break;
            }
            let mut value = || {
                words
                    .next()
                    .with_context(|| format!("{} needs a value.", word.display()))
            };
            let mut text = || value().map(|value| value.to_string_lossy().into_owned());
            match word.to_str() {
                Some("--app") => wanted.app = text()?,
                Some("--name") => wanted.name = text()?,
                Some("--icon") => wanted.icon = text()?,
                Some("--source") => {
                    let source = serde_json::Value::from(text()?);
                    wanted.source =
                        Some(serde_json::from_value(source).context("No such source.")?);
                }
                Some("--file") => wanted.files.push(value()?.into()),
                Some("--package") => wanted.package = Some(value()?.into()),
                Some("--root") => {
                    let root = PathBuf::from(value()?);
                    // It usually is a link beside the downloads, which isn't in the room.
                    wanted.root = Some(root.canonicalize().unwrap_or(root));
                }
                Some("--app-dir") => wanted.app_dir = Some(value()?.into()),
                _ => bail!("{} isn't a part of this command.", word.display()),
            }
        }
        // It becomes the name of a folder.
        let app = &wanted.app;
        if app.is_empty() || app.len() > 200 || app.starts_with('.') || app.contains(['/', '\0']) {
            bail!("\"{app}\" can't be the ID of an app.");
        }
        if wanted.program.as_os_str().is_empty() {
            bail!("There is no program to start.");
        }
        if wanted.name.is_empty() {
            wanted.name = wanted.app.clone();
        }
        wanted.find_libraries();
        Ok(wanted)
    }

    /// The entry in the Start menu names the folders with the libraries of a download (`doma_downloads`). Here it is known what else is
    /// around the app, so this has the last word. Entries stay as they are, because an earlier Doma needs them like that.
    fn find_libraries(&mut self) {
        const USUAL: [&str; 3] = [
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib",
        ];
        if self.app_dir.is_none() || self.program != Path::new("/usr/bin/env") {
            return;
        }
        let first = self.arguments.first().and_then(|word| word.to_str());
        let Some(folders) = first.and_then(|word| word.strip_prefix("LD_LIBRARY_PATH=")) else {
            return;
        };
        // Another value is the wish of whoever made the app.
        if !folders.split(':').all(|folder| USUAL.contains(&folder)) {
            return;
        }
        if self.tree().has_libc() {
            self.arguments.remove(0);
        } else {
            self.arguments[0] = format!("LD_LIBRARY_PATH={folders}:{DRIVERS}").into();
        }
    }

    /// The program in its package. `None`: it isn't from the store, or is only there in the room.
    fn in_package(&self) -> Option<PathBuf> {
        let is_outside = self.root.is_none();
        is_outside
            .then(|| store::program_in_package(&self.program))
            .flatten()
    }

    fn package(&self) -> Option<PathBuf> {
        let package = self.package.as_deref().and_then(store::item);
        package.or_else(|| store::item(&self.in_package()?))
    }

    fn tree(&self) -> Tree {
        Tree {
            root: self.root.clone(),
            app: self.app_dir.clone(),
        }
    }

    fn source(&self) -> Source {
        self.source.unwrap_or(Source::of(&self.app))
    }
}

/// What a second `doma-room` for the same app asks of the first one.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Join {
    /// Rooms of two apps could have the same folder, because its name is short.
    app: String,
    program: PathBuf,
    arguments: Vec<OsString>,
    environment: BTreeMap<String, OsString>,
    folder: PathBuf,
    files: Vec<PathBuf>,
}

/// Where things are for the owner.
struct Owner {
    person: Person,
    runtime: PathBuf,
}

impl Owner {
    fn look() -> Result<Owner> {
        let folder = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let uid = rustix::process::getuid().as_raw();
        let home = folder("HOME").context("Nobody says where your home folder is.")?;
        let user = std::env::var("USER")
            .ok()
            .filter(|name| !name.is_empty() && !name.contains([':', '\n']));
        Ok(Owner {
            person: Person {
                uid,
                gid: rustix::process::getgid().as_raw(),
                user: user.unwrap_or_else(|| "owner".into()),
                home,
            },
            runtime: folder("XDG_RUNTIME_DIR").unwrap_or_else(|| format!("/run/user/{uid}").into()),
        })
    }
}

/// Runs the app until it ends. The number is what this program ends with.
pub async fn run(wanted: Wanted) -> Result<i32> {
    begun();
    let owner = Owner::look()?;
    let rooms = owner.runtime.join("doma/rooms");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&rooms)?;
    // Short, because the path of a socket can't be longer than 107 characters.
    let short = &hex::encode(Sha256::digest(&wanted.app))[..12];
    let folder = rooms.join(short);
    let bus = zbus::Connection::session()
        .await
        .context("There is no message bus.")?;
    let Some(lock) = lock_or_join(&folder, &wanted).await? else {
        unreachable!("it says how it ended")
    };
    match lock {
        Turn::Joined(code) => Ok(code),
        Turn::First(lock) => first(wanted, owner, folder, bus, lock).await,
    }
}

enum Turn {
    /// Nobody else runs this app, for as long as this is open.
    First(File),
    /// It ran in the room of another one, and has ended.
    Joined(i32),
}

async fn lock_or_join(folder: &Path, wanted: &Wanted) -> Result<Option<Turn>> {
    let lock = File::create(folder.with_extension("lock"))?;
    // The other one may be about to open its socket, or be on its way out. Neither takes long.
    let mut problem = None;
    for _ in 0..500 {
        if flock(&lock, FlockOperation::NonBlockingLockExclusive).is_ok() {
            return Ok(Some(Turn::First(lock)));
        }
        match UnixStream::connect(folder.join("control")).await {
            Ok(socket) => {
                if let Some(code) = join(socket, wanted).await? {
                    return Ok(Some(Turn::Joined(code)));
                }
            }
            Err(why) => problem = Some(why),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Err(anyhow!(
        "It is running already, but doesn't answer ({problem:?})."
    ))
}

/// `None`: the room ended before it could take this one.
async fn join(mut socket: UnixStream, wanted: &Wanted) -> Result<Option<i32>> {
    let join = Join {
        app: wanted.app.clone(),
        program: wanted.in_package().unwrap_or(wanted.program.clone()),
        arguments: wanted.arguments.clone(),
        environment: etc::taken(std::env::vars_os()),
        folder: std::env::current_dir().unwrap_or_else(|_| "/".into()),
        files: wanted.files.clone(),
    };
    let mut line = Vec::new();
    lines::send(&mut line, &join)?;
    if socket.write_all(&line).await.is_err() {
        return Ok(None);
    }
    let mut incoming = Lines::default();
    let mut some = [0; 4096];
    let mut has_started = false;
    loop {
        while let Some(news) = incoming.take() {
            match news? {
                FromRoom::Started { .. } => has_started = true,
                FromRoom::Failed { why, .. } => bail!("Its program doesn't start: {why}."),
                FromRoom::Ended { code, .. } => return Ok(Some(code)),
                _ => {}
            }
        }
        match socket.read(&mut some).await {
            // The whole room has ended, and this program with it.
            Ok(0) | Err(_) if has_started => return Ok(Some(0)),
            Ok(0) | Err(_) => return Ok(None),
            Ok(length) => incoming.add(&some[..length]),
        }
    }
}

async fn first(
    wanted: Wanted,
    owner: Owner,
    folder: PathBuf,
    bus: zbus::Connection,
    lock: File,
) -> Result<i32> {
    // Left by one that was cut off. Everything in its room has ended with it, and nothing was mounted out here.
    let _ = fs::remove_dir_all(&folder);
    DirBuilder::new().mode(0o700).create(&folder)?;
    let own_runtime = folder.join("run");
    DirBuilder::new().mode(0o700).create(&own_runtime)?;
    // From here on, others can wait for this room, also while the owner is still being asked.
    let control = UnixListener::bind(folder.join("control"))?;

    // Finding out what the app needs can go on while the service or the owner thinks.
    let looking = tokio::task::spawn_blocking({
        let wanted = wanted.clone();
        move || look(&wanted)
    });
    let service = PermissionsProxy::builder(&bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let home = &owner.person.home;
    let files = wanted.files.iter().filter_map(|file| written(file, home));
    let start = doma_permissions::Start {
        app: wanted.app.clone(),
        name: wanted.name.clone(),
        icon: wanted.icon.clone(),
        source: wanted.source(),
        files: files.collect(),
        at_first: at_first(&wanted, home),
    };
    let started = service.start(&serde_json::to_string(&start)?).await;
    let started = started.context("Doma can't find out what it may do.")?;
    let started: Started =
        serde_json::from_str(&started).context("Doma can't find out what it may do.")?;
    if !started.start {
        let _ = fs::remove_dir_all(&folder);
        return Ok(0);
    }
    if started.app.everything && wanted.source() == Source::Nixpkgs {
        let _ = fs::remove_dir_all(&folder);
        drop(lock);
        // Without a room, it is as if this program had never been there.
        let mut arguments = wanted.arguments;
        let path = std::env::var_os("PATH");
        doma_who::electron::keep_passwords(&wanted.program, &mut arguments, path.as_deref());
        let problem = Command::new(&wanted.program).args(&arguments).exec();
        bail!("Its program doesn't start: {problem}.");
    }
    let found = looking.await??;
    tracing::debug!(after = ?begun(), "it may start, and what it needs is known");
    let gate = RoomGate::new(
        service,
        started.run.clone(),
        started.app.clone(),
        started.everywhere.clone(),
    );
    let gate = gate.await?;

    let rooms = home.join(".local/share/doma/rooms").join(&wanted.app);
    let own_home = rooms.join("home");
    // Even the guard's fallback can make a test file in the app's home.
    let _profile = share_profile(&rooms)?;
    guarded::says(&in_room(&wanted, &found.program), &own_home).await?;
    for folder in [".config", ".cache", ".local"] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(own_home.join(folder))?;
    }
    if wanted.source() == Source::Flathub {
        fs::create_dir_all(own_home.join(".var"))?;
    }
    let room = Arc::new(Room {
        app: wanted.app.clone(),
        name: wanted.name.clone(),
        icon: wanted.icon.clone(),
        source: wanted.source(),
        run: started.run,
        answers: started.app,
        everywhere: started.everywhere,
        gate: Arc::new(Held(gate.clone())),
        now: gate.answers(),
        bus,
        uid: owner.person.uid,
        home: home.clone(),
        own_home,
        runtime: owner.runtime.clone(),
        folder: folder.clone(),
        own_runtime,
        program: found.program.clone(),
        closure: found.closure.clone(),
        trees: wanted.tree().places(home, wanted.source()),
    });
    let ended = Opening {
        wanted,
        owner,
        room,
        found,
        gate: gate.clone(),
        rooms,
    }
    .open(control)
    .await;
    gate.tell_used().await;
    let _ = fs::remove_dir_all(&folder);
    drop(lock);
    ended
}

/// All ordinary rooms may use this profile together. The runtime lock
/// above is for joining one session and does not cover another session.
pub(crate) fn share_profile(room: &Path) -> std::io::Result<OwnedFd> {
    use rustix::fs::{Mode, OFlags, open};

    // Only the enclosing directory. The guard must answer before we
    // create or open the app's private home.
    DirBuilder::new().recursive(true).mode(0o700).create(room)?;
    let held = open(
        room,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    flock(&held, FlockOperation::NonBlockingLockShared)?;
    Ok(held)
}

/// For the guard of protected files.
fn in_room(wanted: &Wanted, program: &Path) -> InRoom {
    let trees = [&wanted.root, &wanted.app_dir];
    InRoom {
        app: wanted.app.clone(),
        name: wanted.name.clone(),
        icon: wanted.icon.clone(),
        program: program.into(),
        package: wanted.package(),
        trees: trees.into_iter().flatten().cloned().collect(),
    }
}

/// A browser is there for the internet, so a new one from nixpkgs starts with a yes for that. An app from Flathub says itself what it
/// needs, and one that doesn't need the internet starts with a no. A stranger has written that, so it never gives an app more.
fn at_first(wanted: &Wanted, home: &Path) -> BTreeMap<Kind, Level> {
    if let (Source::Flathub, Some(id)) = (wanted.source(), wanted.app.strip_prefix("flathub.")) {
        let place = home.join(bubble::FLATHUB).join("app").join(id);
        let metadata = fs::read_to_string(place.join("current/active/metadata"));
        let is_offline = metadata.is_ok_and(|metadata| !shares_the_network(&metadata));
        return is_offline
            .then_some((Kind::Internet, Level::No))
            .into_iter()
            .collect();
    }
    let package = wanted
        .package()
        .filter(|_| wanted.source() == Source::Nixpkgs);
    let folder = package.map(|package| package.join("share/applications"));
    let files = folder.and_then(|folder| fs::read_dir(folder).ok());
    let mut files = files.into_iter().flatten().flatten();
    let is_browser = files.any(|file| {
        let text = fs::read_to_string(file.path()).unwrap_or_default();
        web_browser(&text)
    });
    nix_at_first(is_browser)
}

pub(crate) fn web_browser(entry: &str) -> bool {
    entry
        .lines()
        .filter_map(|line| line.strip_prefix("Categories="))
        .any(|line| line.split(';').any(|one| one == "WebBrowser"))
}

pub(crate) fn nix_at_first(browser: bool) -> BTreeMap<Kind, Level> {
    browser
        .then_some((Kind::Internet, Level::Yes))
        .into_iter()
        .collect()
}

/// Whether the metadata of a Flatpak app has the network in it: `shared=network;ipc;` below `[Context]`.
fn shares_the_network(metadata: &str) -> bool {
    let mut lines = metadata.lines().map(str::trim);
    lines.any(|line| line == "[Context]")
        && lines
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.strip_prefix("shared")?.trim_start().strip_prefix('='))
            .any(|shared| shared.split(';').any(|one| one.trim() == "network"))
}

/// The time since this program was started.
fn begun() -> Duration {
    static BEGUN: OnceLock<Instant> = OnceLock::new();
    BEGUN.get_or_init(Instant::now).elapsed()
}

/// What is known about an app without asking anybody.
struct Found {
    program: PathBuf,
    system: System,
    closure: store::Closure,
}

fn look(wanted: &Wanted) -> Result<Found> {
    let program = wanted.in_package();
    let system = System::look();
    let package = wanted.package();
    let own = match &package {
        Some(package) => {
            // The program can be another one, such as `env`.
            let both: Vec<PathBuf> = std::iter::once(package.clone())
                .chain(program.clone())
                .collect();
            let mut own = store::closure_of(&both)?;
            // The first one is the package itself.
            own.retain(|item| item != package);
            own.insert(0, package.clone());
            own
        }
        // A download, with its programs somewhere in its own folder.
        None if wanted.app_dir.is_some() || wanted.root.is_some() => Vec::new(),
        None => bail!(
            "{} isn't an app from the Nix store.",
            wanted.program.display()
        ),
    };
    let mut needed = system.store();
    needed.extend(store::needs_of_doma());
    needed.extend(wanted.root.clone());
    let system_store = store::closure_of(&needed)?;
    Ok(Found {
        program: program.unwrap_or_else(|| wanted.program.clone()),
        closure: store::Closure {
            own,
            system: system_store,
        },
        system,
    })
}

struct Opening {
    wanted: Wanted,
    owner: Owner,
    room: Arc<Room>,
    found: Found,
    gate: Arc<RoomGate>,
    /// `~/.local/share/doma/rooms/<id>`
    rooms: PathBuf,
}

impl Opening {
    async fn open(self, control: UnixListener) -> Result<i32> {
        let Opening {
            wanted,
            owner,
            room,
            found,
            gate,
            rooms,
        } = self;
        let isolated = !room.answers.everything;
        let tree = wanted.tree();
        let machine = etc::machine_id(&rooms.join("machine-id"))?;
        etc::write(
            &room.folder.join("etc"),
            &owner.person,
            &machine,
            &found.system,
        )?;
        if let Some(root) = &tree.root {
            etc::add_tree(&room.folder.join("etc"), root, tree.has_libc())?;
        }

        // Each part ends when its value goes, at the end of this function.
        let mut extras = Extras::default();
        let us = std::env::current_exe()?;
        let inside = extras.program(&us);
        let mut parts = None;
        let mut links = None;
        if isolated {
            let bus = bus::open(&room)?;
            let mut screen = None;
            let mut x11 = None;
            // Somebody can start an app without any desktop, for example over SSH.
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                let opened = wayland::open(&room, &mut extras).await?;
                x11 = Some(x11::open(&room, Some(opened.socket()), &mut extras).await?);
                screen = Some(opened);
            }
            crate::keys::open(&room, &mut extras);
            let sound = sound::open(&room, &mut extras).await?;
            let builds = crate::builds::open(&room, &mut extras)?;
            let programs = Arc::new(programs::open(&room, &mut extras).await?);
            parts = Some((bus, screen, x11, sound, builds, programs));
            tracing::debug!(after = ?begun(), "everything around the room is there");
        } else {
            links = Some(crate::outside::Outside::open_links(&room, &mut extras).await?);
        }
        let programs = parts.as_ref().map(|(.., programs)| programs.clone());

        let mut paths: HashSet<PathBuf> =
            room.closure.all().into_iter().map(PathBuf::from).collect();
        if !extras.store.is_empty() {
            let more = std::mem::take(&mut extras.store);
            paths.extend(tokio::task::spawn_blocking(move || store::closure_of(&more)).await??);
        }
        etc::make_places(&room.folder.join("etc"), &extras)?;
        let limit = more_files();
        let store_at = room.folder.join("store");
        let files_at = room.folder.join("files");
        let order = Order {
            own_network: isolated,
            store: if isolated {
                paths.into_iter().collect()
            } else {
                Vec::new()
            },
            store_at: store_at.clone(),
            files_at: isolated.then(|| files_at.clone()),
            filter: isolated,
            hold: isolated,
            bubblewrap: crate::tool("bwrap"),
            arguments: Vec::new(),
        };
        let (mut child, stage, to_room) = start_stage(&us, &order)?;
        let made = tokio::time::timeout(MADE_WITHIN, make(stage));
        let (stage, made, mut descriptors) = made.await.context("The kernel doesn't answer.")??;
        tracing::debug!(after = ?begun(), "its network and its part of the store are there");
        let mut net = None;
        if made.network {
            let options = doma_room_net::Options::default();
            let medium = doma_room_net::Medium::Ip;
            net = Some(doma_room_net::run(
                descriptors.remove(0),
                medium,
                room.gate.clone(),
                options,
            )?);
        }
        let mut served = None;
        let mut places = Vec::new();
        if made.files {
            let folders = doma_room_files::Folders {
                home: room.home.clone(),
                own: room.own_home.clone(),
                others: others(&room.runtime),
            };
            places = folders.places(&files_at);
            let everywhere = room.everywhere.clone();
            served = Some(doma_room_files::serve(
                descriptors.remove(0),
                folders,
                room.gate.clone(),
                everywhere,
            )?);
        }
        let outside = Outside {
            room: &room,
            system: &found.system,
            tree: &tree,
            extras: &extras,
            store: &store_at,
            files: &places,
        };
        let mut arguments = match isolated {
            true => bubble::arguments(&outside),
            false => bubble::everything(&outside),
        };
        arguments.extend(["--".into(), inside.into(), "inside".into()]);
        lines::send(&stage, &arguments)?;
        // It may say more: the listener for programs, or that something went wrong. Its socket ends when bubblewrap starts.
        let rest = tokio::task::spawn_blocking({
            let room = room.clone();
            move || listen(stage, programs, room)
        });

        let environment = environment(&owner, &room, &found.system, &tree, &extras, isolated);
        let started = Start {
            id: 0,
            program: found.program.clone(),
            arguments: wanted.arguments.clone(),
            environment,
            folder: std::env::current_dir().unwrap_or_else(|_| "/".into()),
            files: Some(limit),
            keeps_passwords: !isolated,
        };
        let asked = in_room(&wanted, &found.program);
        let mut watch = Watch::new(room.clone(), asked, to_room, started)?;
        let ready = async {
            tokio::select! {
                ready = watch.ready() => ready,
                ended = child.wait() => {
                    match rest.await {
                        Ok(Err(why)) => Err(why),
                        _ => Err(anyhow!("Its room can't be made ({ended:?}). The log of the computer says more.")),
                    }
                }
            }
        };
        tokio::time::timeout(MADE_WITHIN, ready)
            .await
            .context("The kernel takes too long to make its room.")??;
        tracing::info!(after = ?begun(), "the room of {} is open", room.app);

        let mut changes = gate.answers();
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let code = loop {
            tokio::select! {
                code = watch.go_on(&control) => break code?,
                _ = terminate.recv() => watch.terminate().await,
                _ = interrupt.recv() => watch.terminate().await,
                Ok(()) = changes.changed() => {
                    if let Some(net) = &net {
                        net.check_again();
                    }
                    if let Some(served) = &served {
                        served.everywhere(changes.borrow_and_update().1.clone());
                    }
                }
                _ = child.wait() => break watch.code(),
            }
        };
        // Whoever wants the app from now on waits for this one to be gone, and starts anew.
        drop(control);
        let _ = child.kill().await;
        drop((net, served, parts, links));
        Ok(code)
    }
}

/// Programs that aren't from Nix don't know where the graphics drivers are.
const DRIVERS: &str = "/run/opengl-driver/lib";

/// Places of the owner outside of Home that the app sees through Doma, too.
fn others(runtime: &Path) -> Vec<PathBuf> {
    // What one app opens in another one is here for a while, see `outside/links.rs`.
    let opened = runtime.join("doma/opened");
    let _ = DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&opened);
    let places = ["/run/media", "/media", "/mnt"].map(PathBuf::from);
    let all = places.into_iter().chain([opened]);
    all.filter(|place| place.is_dir()).collect()
}

/// The app's whole environment.
fn environment(
    owner: &Owner,
    room: &Room,
    system: &System,
    tree: &Tree,
    extras: &Extras,
    isolated: bool,
) -> BTreeMap<String, OsString> {
    if !isolated {
        return everything_environment(std::env::vars_os(), tree, extras);
    }
    let mut all = etc::taken(std::env::vars_os());
    all.extend(etc::environment(&owner.person, &owner.runtime, system));
    let bus = format!("unix:path={}", owner.runtime.join("bus").display());
    all.insert("DBUS_SESSION_BUS_ADDRESS".into(), bus.into());
    let package = room.closure.own.first();
    let share = package.map(|package| package.join("share"));
    let usr = tree.root.as_ref().map(|_| PathBuf::from("/usr/share"));
    let data = share
        .into_iter()
        .chain(usr)
        .chain([Path::new(INSIDE).join("share")]);
    all.insert(
        "XDG_DATA_DIRS".into(),
        std::env::join_paths(data).unwrap_or_default(),
    );
    let own = package.map(|package| package.join("bin"));
    let usual = ["/usr/bin", "/bin"].map(PathBuf::from);
    let path = extras
        .path
        .iter()
        .cloned()
        .chain(own)
        .chain(usual)
        .chain(extras.path_last.iter().cloned());
    all.insert(
        "PATH".into(),
        std::env::join_paths(path).unwrap_or_default(),
    );
    if tree.root.is_some() && !tree.has_libc() {
        // Its programs know nothing of Nix, and so not where the graphics drivers are.
        all.insert("LD_LIBRARY_PATH".into(), DRIVERS.into());
    }
    if room.source == Source::Flathub {
        let user = room.home.join(bubble::FLATHUB);
        all.insert("FLATPAK_USER_DIR".into(), user.into());
    }
    all.extend(extras.environment.clone());
    all
}

fn everything_environment(
    vars: impl Iterator<Item = (OsString, OsString)>,
    tree: &Tree,
    extras: &Extras,
) -> BTreeMap<String, OsString> {
    let mut all: BTreeMap<String, OsString> = vars
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value)))
        .collect();
    if !extras.path.is_empty() {
        let before = all.get("PATH").cloned().unwrap_or_default();
        let rest = (!before.is_empty())
            .then(|| std::env::split_paths(&before))
            .into_iter()
            .flatten();
        let path = extras.path.iter().cloned().chain(rest);
        all.insert("PATH".into(), std::env::join_paths(path).unwrap_or(before));
    }
    if tree.root.is_some() && !tree.has_libc() {
        let before = all.get("LD_LIBRARY_PATH").cloned().unwrap_or_default();
        let both = [OsStr::new(DRIVERS), &before].join(OsStr::new(":"));
        all.insert("LD_LIBRARY_PATH".into(), both);
    }
    all
}

/// Every connection of the app needs a descriptor here. Returns how many files a program may have open that asks for no more.
fn more_files() -> u64 {
    let before = getrlimit(Resource::Nofile);
    let more = Rlimit {
        current: before.maximum,
        maximum: before.maximum,
    };
    if let Err(why) = setrlimit(Resource::Nofile, more) {
        tracing::debug!("the app can't have more connections than usual: {why}");
    }
    before.current.unwrap_or(1024)
}

/// Starts the first stage. Returns our ends of its two sockets. Call it on the main thread, because the room ends with the thread that
/// starts it.
fn start_stage(us: &Path, order: &Order) -> Result<(tokio::process::Child, Socket, Socket)> {
    let (stage, for_stage) = Socket::pair()?;
    let (to_room, for_room) = Socket::pair()?;
    let mut command = Command::new(us);
    command.arg("stage");
    crate::ends_with_us(&mut command);
    // At numbers that aren't among the ones they are for.
    let from = [high(for_stage.into())?, high(for_room.into())?];
    let numbers = [
        (from[0].as_raw_fd(), stage::SOCKET),
        (from[1].as_raw_fd(), stage::INSIDE),
    ];
    // SAFETY: only system calls, on descriptors that are open until `spawn` has returned.
    unsafe {
        command.pre_exec(move || {
            for (from, to) in numbers {
                if libc::dup2(from, to) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let child = tokio::process::Command::from(command)
        .spawn()
        .context("Its room can't be made.")?;
    lines::send(&stage, order)?;
    Ok((child, stage, to_room))
}

fn high(descriptor: OwnedFd) -> std::io::Result<OwnedFd> {
    const FROM: RawFd = 10;
    // SAFETY: the new descriptor belongs to nobody else.
    unsafe {
        match libc::fcntl(descriptor.as_raw_fd(), libc::F_DUPFD_CLOEXEC, FROM) {
            -1 => Err(std::io::Error::last_os_error()),
            number => Ok(OwnedFd::from_raw_fd(number)),
        }
    }
}

/// Waits for what the first stage has made.
async fn make(stage: Socket) -> Result<(Socket, Made, Vec<OwnedFd>)> {
    tokio::task::spawn_blocking(move || {
        let (kind, descriptors) =
            lines::take_descriptors(&stage)?.context("Its room can't be made.")?;
        if kind != stage::MADE {
            bail!(rest_of(&stage));
        }
        let made: Made = Lines::default()
            .wait(&stage)?
            .context("Its room can't be made.")?;
        if descriptors.len() != usize::from(made.network) + usize::from(made.files) {
            bail!("Its room can't be made. Something is missing.");
        }
        Ok((stage, made, descriptors))
    })
    .await?
}

/// What went wrong, in the words of the first stage.
fn rest_of(mut stage: &Socket) -> String {
    let mut text = String::new();
    let _ = stage.read_to_string(&mut text);
    text
}

fn listen(stage: Socket, programs: Option<Arc<programs::Programs>>, room: Arc<Room>) -> Result<()> {
    while let Some((kind, mut descriptors)) = lines::take_descriptors(&stage)? {
        match (kind, descriptors.pop(), &programs) {
            (stage::LISTENER, Some(listener), Some(programs)) => {
                programs.listen(room.clone(), listener)
            }
            _ => bail!(rest_of(&stage)),
        }
    }
    Ok(())
}

/// The programs in the room, and whoever waits for them.
struct Watch {
    room: Arc<Room>,
    /// What the guard of protected files has heard.
    asked: InRoom,
    to_room: OwnedWriteHalf,
    from_room: mpsc::UnboundedReceiver<FromRoom>,
    /// The app itself, until the room is ready.
    first: Option<Start>,
    /// For the programs that others ask for.
    pattern: Start,
    running: HashMap<u64, Option<UnixStream>>,
    next: u64,
    /// The app's own end. It is what this program ends with.
    code: Option<i32>,
    joined: mpsc::UnboundedReceiver<(Join, UnixStream)>,
    joining: mpsc::UnboundedSender<(Join, UnixStream)>,
    /// When the last program was started.
    last: Instant,
    /// When to look whether what is left has a window.
    look_at: Option<tokio::time::Instant>,
}

impl Watch {
    fn new(room: Arc<Room>, asked: InRoom, socket: Socket, first: Start) -> Result<Watch> {
        socket.set_nonblocking(true)?;
        let (mut from, to_room) = UnixStream::from_std(socket)?.into_split();
        let (tell, from_room) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut incoming = Lines::default();
            let mut some = [0; 4096];
            while let Ok(length @ 1..) = from.read(&mut some).await {
                incoming.add(&some[..length]);
                while let Some(news) = incoming.take() {
                    // An app that has taken over the other end can write anything.
                    let Ok(news) = news else { return };
                    let _ = tell.send(news);
                }
            }
        });
        let (joining, joined) = mpsc::unbounded_channel();
        Ok(Watch {
            room,
            asked,
            to_room,
            from_room,
            pattern: Start {
                arguments: Vec::new(),
                ..first.clone()
            },
            first: Some(first),
            running: HashMap::new(),
            next: 1,
            code: None,
            joined,
            joining,
            last: Instant::now(),
            look_at: None,
        })
    }

    fn code(&self) -> i32 {
        self.code.unwrap_or(1)
    }

    async fn tell(&mut self, what: &ToRoom) -> Result<()> {
        let mut line = Vec::new();
        lines::send(&mut line, what)?;
        Ok(self.to_room.write_all(&line).await?)
    }

    async fn terminate(&mut self) {
        if let Err(why) = self.tell(&ToRoom::Terminate).await {
            tracing::debug!("the room is gone already: {why}");
        }
    }

    /// Waits until the room is complete, and until the app has started in it.
    async fn ready(&mut self) -> Result<()> {
        while let Some(news) = self.from_room.recv().await {
            match news {
                FromRoom::Ready => {
                    if let Some(first) = self.first.take() {
                        self.running.insert(first.id, None);
                        self.tell(&ToRoom::Start(first)).await?;
                    }
                }
                FromRoom::Started { .. } => return Ok(()),
                FromRoom::Failed { why, .. } => bail!("Its program doesn't start: {why}."),
                _ => {}
            }
        }
        // Whoever waits for the end of the room says why.
        std::future::pending().await
    }

    /// Returns when nothing in the room is of any use any more.
    async fn go_on(&mut self, control: &UnixListener) -> Result<i32> {
        loop {
            let look = async {
                match self.look_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                news = self.from_room.recv() => match news {
                    None => return Ok(self.code()),
                    Some(news) => if self.hear(news).await { return Ok(self.code()) },
                },
                Ok((socket, _)) = control.accept() => {
                    let joining = self.joining.clone();
                    tokio::spawn(async move {
                        if let Some(join) = read_join(socket).await {
                            let _ = joining.send(join);
                        }
                    });
                }
                Some((join, socket)) = self.joined.recv() => self.start(join, socket).await?,
                () = look => {
                    self.look_at = None;
                    if self.running.is_empty() && !has_window(&self.room) {
                        tracing::info!("the room of {} ends, and with it what was left in there", self.room.app);
                        return Ok(self.code());
                    }
                }
            }
        }
    }

    /// Whether this was the last one.
    async fn hear(&mut self, news: FromRoom) -> bool {
        match &news {
            FromRoom::Empty => return self.running.is_empty(),
            FromRoom::Started { id } | FromRoom::Failed { id, .. } | FromRoom::Ended { id, .. } => {
                if let (0, FromRoom::Ended { code, .. }) = (*id, &news) {
                    self.code = Some(*code);
                }
                let waiting = self.running.get_mut(id).and_then(Option::as_mut);
                if let Some(waiting) = waiting {
                    let mut line = Vec::new();
                    let _ = lines::send(&mut line, &news);
                    // It may have been closed meanwhile.
                    let _ = waiting.write_all(&line).await;
                }
                if !matches!(news, FromRoom::Started { .. }) {
                    self.running.remove(id);
                }
            }
            FromRoom::Ready | FromRoom::Fewer => {}
        }
        // Some apps are started by a small program that ends at once, and some start themselves again. What is left without any
        // window is of no use to anybody.
        if self.running.is_empty() {
            let is_starter = self.last.elapsed() < STARTER;
            let patience = if is_starter { STARTER } else { LEFT_BEHIND };
            self.look_at = Some(tokio::time::Instant::now() + patience);
        }
        false
    }

    async fn start(&mut self, join: Join, mut socket: UnixStream) -> Result<()> {
        if join.app != self.room.app {
            tracing::error!("{:?} wanted into the room of {}", join.app, self.room.app);
            let why = "the folder for its room belongs to another app that is open".into();
            let mut line = Vec::new();
            lines::send(&mut line, &FromRoom::Failed { id: self.next, why })?;
            // It may have gone meanwhile.
            let _ = socket.write_all(&line).await;
            return Ok(());
        }
        let home = &self.room.home;
        let files = join.files.iter().filter_map(|file| {
            Some(FileRule {
                path: written(file, home)?,
                may: May::ReadAndChange,
                is_folder: file.is_dir(),
                last_used: None,
                until_closed: false,
            })
        });
        let files: Vec<FileRule> = files.collect();
        if !files.is_empty() {
            let service = PermissionsProxy::new(&self.room.bus).await?;
            if let Err(why) = service
                .chosen(&self.room.run, &serde_json::to_string(&files)?)
                .await
            {
                tracing::warn!("the app will ask for files that were opened with it: {why}");
            }
        }
        // After an update, the new version isn't in this room. The old one takes the files.
        let own = &self.room.closure.own;
        let is_here = store::item(&join.program).is_none_or(|item| own.contains(&item));
        let mut environment = self.pattern.environment.clone();
        // Whoever has sent this can be any program, so its environment is looked at once more.
        let theirs = join.environment.into_iter();
        environment.extend(etc::taken(theirs.map(|(name, value)| (name.into(), value))));
        let program = if is_here {
            join.program
        } else {
            self.pattern.program.clone()
        };
        let asked = InRoom {
            program: program.clone(),
            ..self.asked.clone()
        };
        if let Err(why) = guarded::says(&asked, &self.room.own_home).await {
            let mut line = Vec::new();
            let why = format!("{why:#}");
            lines::send(&mut line, &FromRoom::Failed { id: self.next, why })?;
            let _ = socket.write_all(&line).await;
            return Ok(());
        }
        let start = Start {
            id: self.next,
            program,
            arguments: join.arguments,
            environment,
            folder: join.folder,
            files: self.pattern.files,
            keeps_passwords: self.pattern.keeps_passwords,
        };
        self.next += 1;
        self.look_at = None;
        self.last = Instant::now();
        self.running.insert(start.id, Some(socket));
        self.tell(&ToRoom::Start(start)).await
    }
}

async fn read_join(mut socket: UnixStream) -> Option<(Join, UnixStream)> {
    let mut incoming = Lines::default();
    let mut some = [0; 4096];
    loop {
        if let Some(join) = incoming.take() {
            return Some((join.ok()?, socket));
        }
        match socket.read(&mut some).await {
            Ok(length @ 1..) => incoming.add(&some[..length]),
            _ => return None,
        }
    }
}

/// Whether somebody in the room is connected to the screen. The kernel lists every connection by the socket that it went to.
fn has_window(room: &Room) -> bool {
    let list = fs::read_to_string("/proc/net/unix").unwrap_or_default();
    // The X server of the room is there as long as the room, and doesn't count.
    windows(&list, &room.folder) > usize::from(x11::runs())
}

/// How many connections to the sockets for Wayland and X are in this list.
fn windows(list: &str, folder: &Path) -> usize {
    const CONNECTED: &str = "03";
    let sockets = [folder.join("wayland-0"), folder.join("x11/X0")];
    let connected = list.lines().filter(|line| {
        let mut words = line.split_whitespace();
        let state = words.nth(5);
        let path = words.nth(1);
        state == Some(CONNECTED)
            && path.is_some_and(|path| sockets.iter().any(|socket| socket == Path::new(path)))
    });
    connected.count()
}

/// Says in one sentence why an app didn't start.
pub async fn tell_owner(name: &str, why: &str) {
    let telling = async {
        let bus = zbus::Connection::session().await?;
        let nothing: Vec<&str> = Vec::new();
        let hints: HashMap<&str, zbus::Variant> = HashMap::new();
        let title = format!("{name} can't be opened");
        let message = ("Doma", 0u32, "warning", title, why, nothing, hints, -1i32);
        bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &message,
        )
        .await
    };
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), telling).await,
        Ok(Ok(_))
    ) {
        tracing::warn!("nobody could be told that {name} doesn't start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the kernel writes it: a listening socket, connections to it, and those of others.
    #[test]
    fn a_window_is_a_connection_to_the_sockets_of_this_room() {
        let list = "Num       RefCount Protocol Flags    Type St Inode Path\n\
             0000000000000000: 00000002 00000000 00010000 0001 01 10 /run/r/wayland-0\n\
             0000000000000000: 00000003 00000000 00000000 0001 03 11 /run/r/wayland-0\n\
             0000000000000000: 00000003 00000000 00000000 0001 03 12\n\
             0000000000000000: 00000003 00000000 00000000 0001 03 13 /run/r/x11/X0\n\
             0000000000000000: 00000003 00000000 00000000 0001 03 14 /run/r/run/wayland-0\n\
             0000000000000000: 00000003 00000000 00000000 0001 03 15 /run/other/wayland-0\n";
        assert_eq!(windows(list, Path::new("/run/r")), 2);
        assert_eq!(windows("", Path::new("/run/r")), 0);
    }

    fn read(words: &[&str]) -> Result<Wanted> {
        Wanted::read(words.iter().map(OsString::from))
    }

    #[test]
    fn an_app_from_flathub_that_needs_no_internet_begins_without_it() {
        let home = tempfile::tempdir().unwrap();
        let place = home.path().join(bubble::FLATHUB);
        let place = place.join("app/org.x.Y/current/active");
        fs::create_dir_all(&place).unwrap();
        let wanted = read(&["--app", "flathub.org.x.Y", "--", "a"]).unwrap();
        let of = |metadata: &str| {
            fs::write(place.join("metadata"), metadata).unwrap();
            at_first(&wanted, home.path())
        };
        let no = BTreeMap::from([(Kind::Internet, Level::No)]);
        assert_eq!(
            of("[Application]\nname=org.x.Y\n\n[Context]\nshared=ipc;\n"),
            no
        );
        assert_eq!(of("[Application]\nname=org.x.Y\n"), no);
        // Only its own part of the file counts.
        assert_eq!(of("[Context]\nsockets=x11;\n[Else]\nshared=network;\n"), no);
        // It is asked for each site, as ever.
        assert!(of("[Context]\nshared=network;ipc;\nsockets=x11;\n").is_empty());
        fs::remove_file(place.join("metadata")).unwrap();
        assert!(at_first(&wanted, home.path()).is_empty());
    }

    #[test]
    fn the_command_line_is_read() {
        let wanted = read(&[
            "--app",
            "org.gimp.GIMP",
            "--name",
            "GIMP",
            "--icon",
            "gimp",
            "--source",
            "nixpkgs",
            "--file",
            "/home/ana/a b.png",
            "--",
            "/bin/gimp",
            "--file",
            "x",
        ])
        .unwrap();
        assert_eq!(wanted.files, [PathBuf::from("/home/ana/a b.png")]);
        assert_eq!(wanted.arguments, ["--file", "x"]);
        assert_eq!(wanted.source(), Source::Nixpkgs);
        assert_eq!(
            read(&["--app", "flathub.x", "--", "a"]).unwrap().source(),
            Source::Flathub
        );
        for wrong in [
            &["--app", "../x", "--", "a"][..],
            &["--app", ".x", "--", "a"],
            &["--", "a"],
            &["--app", "a"],
            &["--app", "a", "--source", "moon", "--", "a"],
            &["--app", "a", "--what", "--", "a"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_libraries_of_a_download_leak_only_without_a_glibc() {
        let folder = tempfile::tempdir().unwrap();
        let app = folder.path().to_str().unwrap();
        let read = |variable: &str| {
            let words = ["--app", "download.x", "--root", "/", "--app-dir", app, "--"];
            let words = words
                .into_iter()
                .chain(["/usr/bin/env", variable, "/usr/bin/x"]);
            Wanted::read(words.map(OsString::from)).unwrap().arguments
        };
        let usual = "LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu";
        let usr = folder.path().join("files/usr");
        fs::create_dir_all(usr.join("lib/x86_64-linux-gnu")).unwrap();
        fs::create_dir_all(usr.join("lib64")).unwrap();
        let with_drivers = format!("{usual}:{DRIVERS}");
        assert_eq!(read(usual), [&*with_drivers, "/usr/bin/x"]);
        fs::write(usr.join("lib/x86_64-linux-gnu/libc.so.6"), "").unwrap();
        // Without its loader, that of nixpkgs starts the app.
        assert_eq!(read(usual), [&*with_drivers, "/usr/bin/x"]);
        fs::write(usr.join("lib64/ld-linux-x86-64.so.2"), "").unwrap();
        assert_eq!(read(usual), ["/usr/bin/x"]);
        let own = "LD_LIBRARY_PATH=/opt/x/lib";
        assert_eq!(read(own), [own, "/usr/bin/x"]);
    }

    #[test]
    fn everything_environment_prepends_openers_to_path() {
        let mut extras = Extras::default();
        extras.path.push(PathBuf::from("/run/doma-room/openers"));
        let env = everything_environment(
            [
                (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
                (OsString::from("HOME"), OsString::from("/home/ana")),
            ]
            .into_iter(),
            &Tree::default(),
            &extras,
        );
        assert_eq!(
            env["PATH"],
            OsString::from("/run/doma-room/openers:/usr/bin:/bin")
        );
        assert_eq!(env["HOME"], OsString::from("/home/ana"));

        let empty_path = everything_environment(std::iter::empty(), &Tree::default(), &extras);
        assert_eq!(empty_path["PATH"], OsString::from("/run/doma-room/openers"));
    }
}

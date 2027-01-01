//! Starts the protection, and waits for what happens. At rest, nothing of this runs: the kernel wakes it.

use super::kernel::{Kernel, Key};
use super::store::{Proven, Store};
use super::systemd::Before;
use super::{Files, nix};
use doma_guard::files::{InRoom, Program};
use doma_protected::Protection;
use rustix::fs::inotify;
use std::collections::BTreeSet;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::time::Instant;

/// So long the sign-in waits for this at most.
const AT_THE_START: Duration = Duration::from_millis(4500);
/// Of that, for telling the kernel.
const A_LAST_MOMENT: Duration = Duration::from_secs(1);
/// Nix writes many folders one after the other, and a folder is often made and then moved.
const SETTLES: Duration = Duration::from_millis(200);
const A_MOMENT: Duration = Duration::from_millis(3);

/// Everything until the sign-in may go on. What isn't done after a few seconds goes on by itself.
pub async fn start(files: &Arc<Files>, before: Before) {
    let end = Instant::now() + AT_THE_START;
    let started = tokio::task::spawn_blocking(Protection::start).await;
    let kernel = match started {
        Ok(Ok(protection)) => {
            listen(files, &protection);
            Ok(Box::new(protection) as Box<dyn Kernel>)
        }
        Ok(Err(error)) => Err(error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    begin(files, kernel, before, end).await;
}

/// The same with a kernel that is there already.
pub async fn begin(
    files: &Arc<Files>,
    kernel: Result<Box<dyn Kernel>, String>,
    before: Before,
    end: Instant,
) {
    files.has_kernel(kernel, before);
    files.go_on();
    // What was found the last time is enough for now. Without that, nothing is protected before it is known who may open it, or the owner
    // would be refused. An old protection goes on meanwhile.
    let own = files.clone();
    let knows = tokio::task::spawn_blocking(move || own.knows_programs()).await;
    let knows = knows.unwrap_or(false);
    // Both go on if they take longer than somebody may have to wait.
    let last = end - A_LAST_MOMENT;
    let rooms = tokio::spawn(find_rooms(files.clone()));
    let _ = tokio::time::timeout_at(last, rooms).await;
    let own = files.clone();
    let look = tokio::spawn(async move {
        match knows {
            true => own.find_programs().await,
            false => own.find_first_programs().await,
        }
        own.wakes.programs.notify_one();
    });
    let is_done = tokio::time::timeout_at(last, look).await.is_ok();
    if knows || is_done {
        let _ = tokio::time::timeout_at(end, files.refresh()).await;
    }
    {
        let world = files.world();
        let programs: usize = world.found.programs.values().map(BTreeSet::len).sum();
        let folders = world.found.code.len();
        tracing::info!(
            is_done,
            knows,
            programs,
            folders,
            "protected files are looked after"
        );
    }
    files.wakes.places.notify_one();
    tokio::spawn(looks_for_programs(files.clone()));
    tokio::spawn(looks_at_places(files.clone()));
    tokio::spawn(hears_of_grants(files.clone()));
    watch_places(files);
    watch_mounts(files);
    watch_the_store(files);
    watch_the_systems(files);
}

async fn looks_for_programs(files: Arc<Files>) {
    loop {
        // A package that Nix has just finished can arrive in the middle of a batch.
        tokio::select! {
            () = files.wakes.urgent.notified() => {}
            () = async {
                files.wakes.programs.notified().await;
                tokio::time::sleep(SETTLES).await;
            } => {}
        }
        files.find_programs().await;
        files.refresh().await;
    }
}

async fn looks_at_places(files: Arc<Files>) {
    loop {
        files.wakes.places.notified().await;
        files.refresh().await;
        tokio::time::sleep(A_MOMENT).await;
    }
}

async fn hears_of_grants(files: Arc<Files>) {
    let mut news = files.guard.changed.listen();
    files.grants_changed();
    while news.changed().await.is_ok() {
        files.grants_changed();
    }
}

/// Calls `then` each time that there is something to read, or that the kernel has something to say.
fn each_time(
    what: &'static str,
    fd: OwnedFd,
    interest: Interest,
    mut then: impl FnMut(&OwnedFd) + Send + 'static,
) {
    // SAFETY: an `OwnedFd` always gives the same number, and closes it only once it is dropped.
    let fd = match unsafe { AsyncFd::register_with_interest(fd, interest) } {
        Ok(fd) => fd,
        Err(error) => {
            tracing::error!("Nobody notices {what}: {error:?}");
            return;
        }
    };
    tokio::spawn(async move {
        while let Ok(mut ready) = fd.ready(interest).await {
            then(fd.get_ref());
            ready.clear_ready();
        }
    });
}

fn listen(files: &Arc<Files>, protection: &Protection) {
    let own = files.clone();
    let notes = protection
        .refusals()
        .and_then(|notes| Ok((notes.as_fd().try_clone_to_owned()?, notes)));
    match notes {
        Ok((fd, mut notes)) => {
            let (send, mut heard) = tokio::sync::mpsc::channel(256);
            each_time("what is refused", fd, Interest::READABLE, move |_| {
                // A flood that nobody can follow is counted less, and that is all.
                let _ = send.try_send(notes.read());
            });
            tokio::spawn(async move {
                while let Some(some) = heard.recv().await {
                    own.heard(some).await;
                }
            });
        }
        Err(error) => tracing::error!("Nobody hears what is refused: {error}"),
    }
    if let Err(error) = super::audit::listen(files.clone(), protection) {
        tracing::warn!("Allowed protected file operations aren't recorded: {error}");
    }
    let files = files.clone();
    match protection.changes().try_clone_to_owned() {
        Ok(fd) => each_time("folders that move", fd, Interest::READABLE, move |_| {
            let mut side = super::locked(&files.side);
            let changed = side.kernel.as_mut().map(|kernel| kernel.has_changed());
            if let Some(changed) = changed.filter(|changed| changed.some) {
                side.told.say_again(changed);
                drop(side);
                // It can be a program that somebody has cleared away.
                files.world().all_anew = true;
                files.wakes.places.notify_one();
                files.wakes.programs.notify_one();
            }
        }),
        Err(error) => tracing::error!("Nobody notices folders that move: {error}"),
    }
}

fn watch_places(files: &Arc<Files>) {
    let own = files.clone();
    let watch = super::locked(&files.expected)
        .as_ref()
        .map(|expected| expected.watch());
    match watch {
        Some(Ok(fd)) => each_time("new folders", fd, Interest::READABLE, move |_| {
            let mut expected = super::locked(&own.expected);
            if expected.as_mut().is_some_and(|expected| expected.came()) {
                own.wakes.places.notify_one();
            }
        }),
        Some(Err(error)) => tracing::error!("Nobody notices new folders: {error}"),
        None => {}
    }
}

/// A folder that is kept from now on comes from another place, and a drive can come back.
fn watch_mounts(files: &Arc<Files>) {
    let own = files.clone();
    match std::fs::File::open("/proc/self/mountinfo") {
        Ok(file) => each_time(
            "new drives",
            file.into(),
            Interest::PRIORITY | Interest::ERROR,
            move |_| {
                own.wakes.places.notify_one();
            },
        ),
        Err(error) => tracing::error!("Nobody notices new drives: {error}"),
    }
}

/// The names in a folder that have something to do with these events.
fn names(watch: &OwnedFd) -> Vec<(inotify::ReadFlags, String)> {
    let mut room = [std::mem::MaybeUninit::uninit(); 16 * 1024];
    let mut events = inotify::Reader::new(watch, &mut room);
    let mut found = Vec::new();
    while let Ok(event) = events.next() {
        let name = event
            .file_name()
            .map(|name| String::from_utf8_lossy(name.to_bytes()).into_owned());
        found.push((event.events(), name.unwrap_or_default()));
    }
    found
}

fn watching(folders: &[&Path], flags: inotify::WatchFlags) -> std::io::Result<OwnedFd> {
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    for folder in folders.iter().filter(|folder| folder.is_dir()) {
        inotify::add_watch(&watch, *folder, flags)?;
    }
    Ok(watch)
}

/// A new version of a program on the list, or a library that one of them could load. Nix is done with a folder when it lets go of its lock.
fn watch_the_store(files: &Arc<Files>) {
    let own = files.clone();
    let flags = inotify::WatchFlags::DELETE | inotify::WatchFlags::MOVED_TO;
    let store = files.store.at(Path::new("/nix/store"));
    match watching(&[&store], flags) {
        Ok(watch) => each_time("new packages", watch, Interest::READABLE, move |watch| {
            let new: BTreeSet<String> = names(watch)
                .into_iter()
                .filter_map(
                    |(events, name)| match events.contains(inotify::ReadFlags::DELETE) {
                        true => name.strip_suffix(".lock").map(String::from),
                        false => Some(name),
                    },
                )
                .collect();
            if new.is_empty() {
                return;
            }
            let known = own.store.packages();
            let mut world = own.world();
            let wanted = world.wanted().programs;
            let mut urgent = false;
            let matters = |name: &String| {
                let path = Path::new("/nix/store").join(name).join("x");
                let found = doma_guard::files::InStore::of(&path);
                found.is_some_and(|found| {
                    urgent |= found.package == "gh";
                    known.contains(&found.package)
                        || wanted
                            .iter()
                            .any(|line: &Program| line.fits_package(&found.package))
                })
            };
            let before = world.new.len();
            world.new.extend(new.into_iter().filter(matters));
            if world.new.len() != before {
                if urgent {
                    own.wakes.urgent.notify_one();
                } else {
                    own.wakes.programs.notify_one();
                }
            }
        }),
        Err(error) => tracing::error!("Nobody notices new packages: {error}"),
    }
}

/// A new system or a new set of apps, which can prove what nobody could prove before.
fn watch_the_systems(files: &Arc<Files>) {
    let own = files.clone();
    let profiles = Path::new("/nix/var/nix/profiles");
    let apps = profiles.join("per-user").join(&files.owner);
    let flags = inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::CREATE;
    match watching(&[profiles, &apps, "/run".as_ref()], flags) {
        Ok(watch) => each_time("a new system", watch, Interest::READABLE, move |watch| {
            let is_one = |(_, name): (_, String)| {
                name == "current-system" || name == "profile" || name.starts_with("system")
            };
            if names(watch).into_iter().any(is_one) {
                own.store.look_again();
                own.world().all_anew = true;
                own.wakes.programs.notify_one();
            }
        }),
        Err(error) => tracing::error!("Nobody notices a new system: {error}"),
    }
}

/// What is known about an app in a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    Real,
    Not,
    /// Nix didn't answer.
    Unsure,
}

/// Whether an app in a room is from the package that it says, and its program, too.
pub fn is_real(store: &Store, room: &InRoom) -> Proof {
    let package = room.package.as_deref().and_then(nix::name);
    let program = nix::name(&room.program);
    let Some(program) = program else {
        // A download or Flathub. It is known by its ID alone.
        return Proof::Not;
    };
    let package = package.unwrap_or_else(|| program.clone());
    // `env` or a shell could start anything in there.
    let is_its_own = package == program || {
        let of = |name: &str| {
            doma_guard::files::InStore::of(&Path::new("/nix/store").join(name).join("x"))
                .map(|found| found.package)
        };
        of(&package) == of(&program)
    };
    let both = BTreeSet::from([package, program]);
    if !is_its_own {
        return Proof::Not;
    }
    match store.prove(&both) {
        Proven { real, .. } if real.len() == both.len() => Proof::Real,
        Proven {
            is_unsure: true, ..
        } => Proof::Unsure,
        Proven { .. } => Proof::Not,
    }
}

/// Rooms that were open before this service knew of them, as after the update that brings it. What `doma-room` was started with says which
/// app it is.
async fn find_rooms(files: Arc<Files>) {
    let own = files.clone();
    let found = tokio::task::spawn_blocking(move || {
        let known: BTreeSet<Key> = own
            .world()
            .running
            .rooms
            .iter()
            .map(|room| room.who)
            .collect();
        let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        let mut found = Vec::new();
        for entry in entries {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
            else {
                continue;
            };
            let name = std::fs::read(entry.path().join("comm")).unwrap_or_default();
            if name.trim_ascii_end() != b"doma-room" {
                continue;
            }
            let Some(chain) = own
                .guard
                .reader
                .of_pid(pid)
                .filter(|chain| chain.is_room_of_doma())
            else {
                continue;
            };
            let who = chain.first().key();
            if let Some(room) = said_by(&chain.first().words).filter(|_| !known.contains(&who)) {
                let proof = is_real(&own.store, &room);
                found.push((who, room, proof));
            }
        }
        found
    });
    for (who, room, proof) in found.await.unwrap_or_default() {
        if let Err(why) = files.enters(who, room, proof) {
            tracing::info!("A room that was open already can't open its files any more: {why:?}");
        }
    }
}

/// `doma-room run --app ID … -- PROGRAM`, see `Wanted::read` in `services/room`.
fn said_by(words: &[String]) -> Option<InRoom> {
    let mut words = words.iter().skip(1);
    if words.next()? != "run" {
        return None;
    }
    let mut room = InRoom::default();
    while let Some(word) = words.next() {
        let value = words.next()?;
        match word.as_str() {
            "--" => {
                room.program =
                    std::fs::canonicalize(value).unwrap_or_else(|_| PathBuf::from(value));
                break;
            }
            "--app" => room.app.clone_from(value),
            "--name" => room.name.clone_from(value),
            "--icon" => room.icon.clone_from(value),
            "--package" => room.package = Some(value.into()),
            "--root" | "--app-dir" => room.trees.push(value.into()),
            _ => {}
        }
    }
    let is_one = !room.app.is_empty()
        && !room.app.contains('/')
        && !room.program.as_os_str().as_bytes().is_empty();
    is_one.then_some(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_that_was_open_before() {
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let room = said_by(&words("doma-room run --app firefox --name Firefox --icon firefox --source nixpkgs --package /nix/store/x -- /none/firefox --app other")).unwrap();
        assert_eq!(
            (room.app.as_str(), room.name.as_str()),
            ("firefox", "Firefox")
        );
        assert_eq!(
            (room.package, room.program),
            (Some("/nix/store/x".into()), "/none/firefox".into())
        );
        for other in [
            "doma-room inside",
            "doma-room",
            "doma-room run --app",
            "doma-room run --app a/b -- /x",
            "doma-room run --app a",
        ] {
            assert_eq!(said_by(&words(other)), None, "{other}");
        }
    }
}

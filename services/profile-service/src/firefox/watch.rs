//! Notices what happens in Firefox. The kernel says when a file is another one, so nothing here ever looks by itself.
//!
//! - **One watch on the folder of the profile,** for the names in [`counts`]. After the first of them, everything within 2 seconds is one look.
//! - **One on `.parentlock`.** Firefox closes it when it ends, and only then, so one event is one end. That look comes at once: after **Restart**, the
//!   next Firefox is there within the blink of an eye.
//! - **One on the folder with the profiles,** for the list of them. As long as there is none, it is on the way there.
//!
//! Doma's own changes make the same events. What nobody has written since the last look isn't looked at again, and an event without another start of
//! Firefox is no end.

use super::folder::Folder;
use super::lock::{AT_MOST, LOCK, QUIET, State, start, take_if_free};
use super::look::{Firefox, Why};
use super::who::{Found, Place};
use crate::error::{Failure, Result};
use doma_firefox_files::File as Kind;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::time::{sleep, timeout};

/// A Firefox that has crashed writes for half a second, and longer if the computer saves what it had in memory.
const PATIENCE: Duration = Duration::from_secs(30);

/// Whether this event in the folder of a profile is about something that somebody can have clicked.
fn counts(name: &[u8], what: ReadFlags) -> bool {
    let replaced = [
        Kind::Prefs,
        Kind::Extensions,
        Kind::ExtensionPreferences,
        Kind::ExtensionSettings,
        Kind::Search,
        Kind::Containers,
        Kind::Handlers,
        Kind::MenuBar,
    ];
    // Firefox writes into its database itself, and closes the journal after that. And the very first `prefs.js` is written in place.
    let written = [Kind::SitesJournal, Kind::Prefs];
    let is_one = |kinds: &[Kind]| kinds.iter().any(|kind| kind.name().as_bytes() == name);
    what.contains(ReadFlags::MOVED_TO) && is_one(&replaced)
        || what.contains(ReadFlags::CLOSE_WRITE) && is_one(&written)
}

fn failed(error: impl std::fmt::Display) -> Failure {
    Failure::failed(format!(
        "Doma can't notice what happens in Firefox: {error}"
    ))
}

/// Hears what the kernel tells about some folders and files.
struct Ear(AsyncFd<OwnedFd>);

struct Event {
    watch: i32,
    what: ReadFlags,
    name: Vec<u8>,
}

/// More has happened than the kernel could keep.
struct TooMuch;

impl Ear {
    fn new() -> Result<Ear> {
        let flags = CreateFlags::CLOEXEC | CreateFlags::NONBLOCK;
        let from = inotify::init(flags).map_err(failed)?;
        // SAFETY: An `OwnedFd` always names the same descriptor, and closes it only when it is dropped. That is after the `AsyncFd` has let go of it.
        let from = unsafe { AsyncFd::register(from) };
        Ok(Ear(from.map_err(|error| failed(error.to_string()))?))
    }

    fn add(&self, folder: &Folder, name: &str, what: WatchFlags) -> Result<i32> {
        // The folder is open, so this leads nowhere else.
        let path = folder.way().join(name);
        let what = what | WatchFlags::DONT_FOLLOW;
        inotify::add_watch(self.0.get_ref(), &path, what).map_err(failed)
    }

    fn events(&self) -> Result<Vec<Event>, TooMuch> {
        let mut events = Vec::new();
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = Reader::new(self.0.get_ref(), &mut buffer);
        loop {
            match reader.next() {
                Ok(event) if event.events().contains(ReadFlags::QUEUE_OVERFLOW) => {
                    return Err(TooMuch);
                }
                Ok(event) => {
                    let name = event.file_name().map(|name| name.to_bytes().to_owned());
                    events.push(Event {
                        watch: event.wd(),
                        what: event.events(),
                        name: name.unwrap_or_default(),
                    });
                }
                Err(Errno::INTR) => {}
                Err(_) => return Ok(events),
            }
        }
    }

    /// Waits for something.
    async fn next(&self) -> Result<Result<Vec<Event>, TooMuch>> {
        let mut ready = self.0.readable().await.map_err(failed)?;
        let events = self.events();
        ready.clear_ready();
        Ok(events)
    }
}

/// What to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Nothing,
    News,
    /// Another Firefox may take part now, or the next folder on the way is there.
    Another,
    /// Firefox has closed its lock.
    Unlocked,
}

/// The folders that one watch is about: that of the profile, and the one with the list or on the way there, with the name that somebody waits for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Aim {
    profile: Option<(String, (u64, u64))>,
    list: Option<(String, (u64, u64))>,
}

/// Everything that is watched for one Firefox.
struct Watch {
    aim: Aim,
    folders: Ear,
    /// In a queue of its own, because the end is all that somebody waits for in between.
    lock: Ear,
    profile: Option<(i32, Folder)>,
    list: Option<i32>,
    has_lock: bool,
}

const WRITTEN: WatchFlags = WatchFlags::MOVED_TO.union(WatchFlags::CLOSE_WRITE);
const COMES: WatchFlags = WatchFlags::MOVED_TO.union(WatchFlags::CREATE);
const FOLDER: WatchFlags = WatchFlags::ONLYDIR.union(WatchFlags::MOVE_SELF);

/// The folder where the list of profiles is or will be, or else the last one that is there on the way, and what comes next in there.
fn list_of(place: &Place) -> io::Result<(Folder, String, WatchFlags)> {
    let (folder, next) = place.as_far_as_there()?;
    Ok(match next {
        None => (folder, Kind::Profiles.name().to_owned(), WRITTEN),
        Some(next) => (folder, next, COMES),
    })
}

impl Aim {
    fn at(found: &Found) -> io::Result<Aim> {
        let mut aim = Aim::default();
        let place = match found {
            Found::Nobody => return Ok(aim),
            Found::Alone(place) | Found::Never(place) => place,
            Found::Here(target) => {
                aim.profile = Some((target.chosen.folder.clone(), target.folder.id()?));
                &target.place
            }
        };
        // With a link on the way, there is nothing to wait for.
        if let Ok((folder, name, _)) = list_of(place) {
            aim.list = Some((name, folder.id()?));
        }
        Ok(aim)
    }
}

impl Watch {
    fn on(found: Found) -> Result<Watch> {
        let mut watch = Watch {
            aim: Aim::at(&found).map_err(failed)?,
            folders: Ear::new()?,
            lock: Ear::new()?,
            profile: None,
            list: None,
            has_lock: false,
        };
        let place = match found {
            Found::Nobody => return Ok(watch),
            Found::Alone(place) | Found::Never(place) => place,
            Found::Here(target) => {
                let number = watch.folders.add(&target.folder, ".", WRITTEN | FOLDER)?;
                watch.profile = Some((number, target.folder));
                watch.listen_for_the_end();
                target.place
            }
        };
        if let Ok((folder, _, what)) = list_of(&place) {
            watch.list = Some(watch.folders.add(&folder, ".", what | FOLDER)?);
        }
        Ok(watch)
    }

    /// The file is only there once Firefox was open. It stays the same one then.
    fn listen_for_the_end(&mut self) {
        if let Some((_, folder)) = self.profile.as_ref().filter(|_| !self.has_lock) {
            let added = self.lock.add(folder, LOCK, WatchFlags::CLOSE_WRITE);
            self.has_lock = added.is_ok();
        }
    }

    fn heard(&self, events: Result<Vec<Event>, TooMuch>) -> Heard {
        let Ok(events) = events else {
            return Heard::Another;
        };
        let mut heard = Heard::Nothing;
        for event in events {
            let Event { watch, what, name } = event;
            let is_gone = what.intersects(ReadFlags::MOVE_SELF | ReadFlags::IGNORED);
            let is_awaited = self.list == Some(watch)
                && self
                    .aim
                    .list
                    .as_ref()
                    .is_some_and(|(next, _)| next.as_bytes() == name);
            if is_gone || is_awaited {
                return Heard::Another;
            }
            if self.profile.as_ref().is_some_and(|(one, _)| *one == watch) && counts(&name, what) {
                heard = Heard::News;
            }
        }
        heard
    }

    /// Waits until something counts.
    async fn next(&mut self) -> Result<Heard> {
        loop {
            let heard = tokio::select! {
                biased;
                events = self.lock.next() => {
                    let _ = events?;
                    Heard::Unlocked
                }
                events = self.folders.next() => self.heard(events?),
            };
            self.listen_for_the_end();
            if heard != Heard::Nothing {
                return Ok(heard);
            }
        }
    }
}

async fn apart<T: Send + 'static>(
    firefox: &Arc<Firefox>,
    work: impl FnOnce(&Firefox) -> Result<T> + Send + 'static,
) -> Result<T> {
    let firefox = Arc::clone(firefox);
    let done = tokio::task::spawn_blocking(move || work(&firefox)).await;
    done.map_err(failed)?
}

/// Waits until this Firefox has really ended. `None`: it runs, or it was never open. Otherwise its [start]. If that is another one than `last`, Doma has
/// the lock then, and the next look takes it over.
async fn end(firefox: &Arc<Firefox>, watch: &Watch, last: Option<u64>) -> Result<Option<u64>> {
    let (Some((_, folder)), Some((name, _))) = (&watch.profile, &watch.aim.profile) else {
        return Ok(None);
    };
    let mut waited = None;
    loop {
        let (folder, name) = (folder.again().map_err(failed)?, name.clone());
        let look = move |firefox: &Firefox| {
            let start = start(&folder).map_err(failed)?;
            // Before anything else, because the next Firefox is there after 30 milliseconds. And not for an end that is over, or Doma's own lock
            // would go on making events.
            let own = match start == last {
                true => None,
                false => take_if_free(&folder).map_err(failed)?,
            };
            let state = firefox.process.state(&folder, &name, own.as_ref());
            let state = state.map_err(failed)?;
            if state.is_closed() {
                firefox.hands_over(own);
            }
            Ok((state, start))
        };
        let (last, process) = match apart(firefox, look).await? {
            // One that has just begun has no lock for a moment, too.
            (State::Runs, _) => return Ok(None),
            (State::Closed, start) => return Ok(start),
            (State::Ending(start, process), _) => (start, process),
        };
        if waited == Some(last) {
            firefox.process.is_over(last);
            return Ok(waited);
        }
        waited = Some(last);
        match process {
            Some(process) => {
                // SAFETY: as in `Ear`. The process stays open for as long as this waits.
                let process = unsafe { AsyncFd::register(process) };
                let process = process.map_err(|error| failed(error.to_string()))?;
                let _ = timeout(PATIENCE, process.readable()).await;
            }
            None => sleep(QUIET).await,
        }
    }
}

/// Calls `look` whenever something has happened in Firefox, one after the other. Never ends, except if the kernel refuses to help.
///
/// It begins with a look, because something may have happened since the last one. Start it once the guard knows this service, and call
/// [`Firefox::is_another`] whenever it has begun to know it again.
pub async fn follow<F: Future<Output = ()>>(
    firefox: Arc<Firefox>,
    mut look: impl FnMut(Why) -> F,
) -> Result<()> {
    let mut watch = Watch::on(apart(&firefox, Firefox::found).await?)?;
    // Which end was looked at last, by the start before it. One from before this has no next Firefox that is about to come.
    let begun = match &watch.profile {
        Some((_, folder)) => start(folder).map_err(failed)?,
        None => None,
    };
    let mut last_end = end(&firefox, &watch, begun).await?;
    let mut why = Some(match last_end {
        Some(_) if last_end != begun => Why::End,
        _ => Why::Asked,
    });
    loop {
        if let Some(why) = why.take() {
            let mut look = pin!(look(why));
            tokio::select! {
                biased;
                () = &mut look => {}
                () = sleep(AT_MOST) => {
                    // Something else keeps the writer busy.
                    firefox.hands_over(None);
                    look.await;
                }
            }
            firefox.hands_over(None);
        }
        match apart(&firefox, Firefox::found).await {
            Ok(found) if Aim::at(&found).map_err(failed)? != watch.aim => {
                // First listen and then look, or something in between would get lost.
                watch = Watch::on(found)?;
                why = Some(Why::News);
                continue;
            }
            Ok(_) => {}
            // The guard has begun anew and doesn't know this service yet. Everything is still watched.
            Err(failure) => tracing::info!("Nobody knows which Firefox takes part: {failure}"),
        }
        watch.listen_for_the_end();
        let mut heard = tokio::select! {
            heard = watch.next() => heard?,
            () = firefox.changed.notified() => Heard::Another,
        };
        if heard == Heard::News
            && let Ok(events) = timeout(QUIET, watch.lock.next()).await
        {
            // Everything until then would be one look. Only the end can't wait.
            let _ = events?;
            heard = Heard::Unlocked;
        }
        why = match heard {
            Heard::Nothing => None,
            Heard::Another => Some(Why::News),
            Heard::News => {
                let is_same = apart(&firefox, Firefox::is_as_seen).await;
                (!is_same.unwrap_or(false)).then_some(Why::News)
            }
            Heard::Unlocked => {
                let end = end(&firefox, &watch, last_end).await;
                let end = end.unwrap_or_else(|failure| {
                    tracing::info!("Nobody knows whether Firefox has ended: {failure}");
                    None
                });
                let is_new = end.is_some() && end != last_end;
                last_end = end.or(last_end);
                is_new.then_some(Why::End)
            }
        };
    }
}

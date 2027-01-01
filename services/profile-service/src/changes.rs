//! What isn't committed, pushed or active yet: the four questions of Your changes, commits and pushes.

use crate::builds;
use crate::caller::Caller;
use crate::error::{Failure, Result};
use crate::held::Held;
use crate::jobs::{Handle, Order};
use crate::others;
use crate::own::Agreed;
use crate::places::{Places, write_whole};
use crate::service::{Loaded, News, Now, Service, Writer};
use crate::{
    apps, arrivals, firefox,
    included::{self, Found, LeftOut, Stamp},
    others::git_host,
};
use doma_bus::types::{Status, Uncommitted};
use doma_history::{ANSWERS_KEY, Cancel, FIREFOX_KEY, Moved, Pushed, Repository, Texts};
use doma_profile::{Difference, differences};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// After this, a Git that somebody killed has left nothing behind any more. A little longer than `doma_history` waits.
const GIT_ENDS: Duration = Duration::from_secs(6);

/// The last answer to [`status`], so that nobody waits for Git to open a menu.
#[derive(Default)]
pub struct Keeper {
    known: Mutex<Known>,
    /// Whoever is looking right now.
    looking: tokio::sync::Mutex<()>,
    /// Somebody waits to look after that.
    next: AtomicBool,
    /// Another program was using Git at the last look, and there will be one more.
    again: AtomicBool,
    /// Since when each change is there, by its ID, with the words it had then.
    dates: Mutex<BTreeMap<String, (String, String)>>,
}

#[derive(Default)]
struct Known {
    /// Nothing while the last answer isn't true any more. Then whoever asks waits for the next one.
    last: Option<Status>,
    /// How often Doma itself has changed something. An answer that was begun before that is old when it is there.
    changes: u64,
}

impl Keeper {
    /// The last answer isn't true any more.
    pub fn is_stale(&self) {
        let mut known = self.known();
        known.last = None;
        known.changes += 1;
    }

    fn last(&self) -> Option<Status> {
        self.known().last.clone()
    }

    /// Keeps an answer, unless something has changed since `changes`.
    fn keep(&self, changes: u64, status: &Status) {
        let mut known = self.known();
        if known.changes == changes {
            known.last = Some(status.clone());
        }
    }

    /// Says since when each change is there: when it was first seen, its file had just been written.
    fn date(&self, places: &Places, changes: &mut [Uncommitted]) {
        let mut dates = self.dates.lock().unwrap_or_else(PoisonError::into_inner);
        let before = std::mem::take(&mut *dates);
        for change in changes {
            let text = &change.difference.text;
            let written = || {
                if let Some(time) = doma_history::standing_clock() {
                    return Some(time);
                }
                let files = change.files.iter().map(|file| places.active().join(file));
                let times = files.filter_map(|file| file.metadata().ok()?.modified().ok());
                // What was removed has no time any more.
                let latest = times.max().unwrap_or_else(std::time::SystemTime::now);
                let time = jiff::Timestamp::try_from(latest).ok()?;
                Some(time.to_string())
            };
            let known = before.get(&change.id).filter(|(then, _)| then == text);
            change.when = known.map(|(_, time)| time.clone()).or_else(written);
            if let Some(time) = &change.when {
                dates.insert(change.id.clone(), (text.clone(), time.clone()));
            }
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What Your changes shows. Answers from memory, and looks beside that whether an included file has changed in the
/// meantime. If so, everybody hears that there is something new to show.
pub async fn status(service: &Arc<Service>) -> Result<Status> {
    let keeper = &service.keeper;
    let Some(last) = keeper.last() else {
        let _looking = keeper.looking.lock().await;
        // Somebody else may have found out in the meantime.
        return match keeper.last() {
            Some(last) => Ok(last),
            None => look(service).await,
        };
    };
    // A look that has begun already may have missed something. But one more is enough for everybody who asks until then.
    if !keeper.next.swap(true, Ordering::SeqCst) {
        let service = Arc::clone(service);
        tokio::spawn(async move {
            let keeper = &service.keeper;
            let _looking = keeper.looking.lock().await;
            keeper.next.store(false, Ordering::SeqCst);
            let before = keeper.last();
            match look(&service).await {
                Ok(now) if before.is_some_and(|before| before != now) => {
                    service.tell_quietly(News::Status);
                }
                Ok(_) => {}
                Err(failure) => tracing::warn!("Nobody knows what isn't committed: {failure}"),
            }
        });
    }
    Ok(last)
}

/// Looks at everything. The caller holds [`Keeper::looking`].
async fn look(service: &Arc<Service>) -> Result<Status> {
    let keeper = &service.keeper;
    // From here on, whatever changes makes this answer old.
    let changes = keeper.known().changes;
    let (mut status, busy) = match service.apart(compute).await {
        Ok(found) => found,
        Err(failure) => {
            keeper.is_stale();
            return Err(failure);
        }
    };
    keeper.date(&service.places, &mut status.uncommitted);
    if service.is_on_the_bus() {
        let session = crate::desktop::waits_for_sign_in(service).await;
        status.pending.extend(session);
        status.pending.extend(builds::at_the_next_start(service));
    }
    keeper.keep(changes, &status);
    if !busy {
        keeper.again.store(false, Ordering::SeqCst);
    } else if !keeper.again.swap(true, Ordering::SeqCst) {
        // Maybe it was killed, and only its lock is left. Doma removes that once it is old enough.
        let service = Arc::clone(service);
        tokio::spawn(async move {
            tokio::time::sleep(GIT_ENDS).await;
            service.tell(News::Status);
        });
    }
    Ok(status)
}

/// Brings everything in the repository folder up to date that comes from the home folder, and the other way round what
/// has arrived and isn't there yet. Returns what the owner should know about these files.
pub fn gather(writer: &Writer, loaded: &Loaded) -> Result<Found> {
    let places = &writer.service.places;
    if let Err(failure) = crate::answers::settle(writer) {
        tracing::warn!("What apps may do isn't in the profile yet: {failure}");
    }
    firefox::look(writer);
    let mut held = Held::now(writer.service);
    held.begin(writer, loaded);
    let (mut seen, _) = arrivals::bring_in(writer, &mut held)?;
    let before = seen.clone();
    let mut look = || -> Result<Found> {
        let mut protected = LeftOut::default();
        let gone = included::collect(writer, loaded, &mut seen, &held, &mut protected)?;
        let not_encrypted =
            others::encrypt_files(writer, loaded, &mut seen, &held, &mut protected)?;
        Ok(Found {
            gone,
            not_encrypted,
            protected,
            cleared_soon: seen.cleared_soon(places, &loaded.setup),
            waiting: arrivals::not_here_yet(&seen),
        })
    };
    let found = look();
    // Even if something failed: the rest was done.
    if seen != before {
        seen.write(places)?;
    }
    found
}

impl Found {
    /// Only the first notice is shown, and most of them can be there for good. So what the owner can lose comes before those. Offer the recovery
    /// key only when it helps with that notice.
    fn add_notices(&self, notices: &mut Vec<String>) -> bool {
        if let [first, more @ ..] = self.cleared_soon.as_slice() {
            let (which, they, are) = match more.len() {
                0 => (first.clone(), "It", "is"),
                1 => (format!("{first} and {}", more[0]), "They", "are"),
                more => (format!("{first} and {more} more files"), "They", "are"),
            };
            let them = if more.is_empty() { "it" } else { "them" };
            notices.push(format!(
                "Another computer left {which} out of your repository. {they} {are} still here, but the next restart \
                 clears {them} away. To keep {them}, include {them} again or move {them} to a folder you keep."
            ));
        }
        let mut protected = self.protected.sentences();
        if self.protected.is_out_of_date() {
            notices.push(protected.remove(0));
        }
        notices.extend(self.waiting.clone());
        let mut needs_key = false;
        if let Some((path, why)) = self.not_encrypted.first() {
            needs_key = notices.is_empty()
                && matches!(why.code.as_ref(), "needs-recovery-key" | "not-allowed");
            notices.push(not_encrypted(path, why));
        }
        notices.extend(protected);
        let gone = self.gone.iter();
        notices.extend(gone.map(|path| format!("{path} is in the profile, but the file is gone.")));
        needs_key
    }
}

fn not_encrypted(path: &str, why: &Failure) -> String {
    match why.text.contains(path) {
        true => why.text.clone(),
        false => format!("{path} can't go into your repository yet. {}", why.text),
    }
}

/// Returns also whether another program was using Git.
fn compute(service: &Arc<Service>) -> Result<(Status, bool)> {
    let places = &service.places;
    let now = service.now();
    let mut status = Status {
        computer: Some(crate::service::this_computer(places)),
        ..Status::default()
    };
    if matches!(now, Now::Nothing) {
        return Ok((status, false));
    }
    let mut notices = Vec::from_iter(service.start.problem());
    let mut busy = false;
    match &now {
        Now::Broken { problems, last, .. } => {
            let first = problems
                .0
                .first()
                .map(ToString::to_string)
                .unwrap_or_default();
            notices.push(match last {
                Some(_) => format!(
                    "Your profile has a problem, so Doma goes on with what it said before. {first}"
                ),
                None => format!(
                    "Your profile can't be read, so this session uses the copy from when this version was built. {first}"
                ),
            });
        }
        Now::Good(loaded) => {
            status.computers = loaded.profile.computers();
            if !status.computers.is_empty() && loaded.known().is_none() {
                notices.push(format!(
                    "This setup isn't for {}, so only a part of it counts here. It is for {}.",
                    loaded.computer,
                    status.computers.join(", ")
                ));
            }
        }
        Now::Nothing => {}
    }
    if status.computers.is_empty() {
        status.computers.extend(status.computer.clone());
    }
    let mut git = || -> Result<()> {
        let uncommitted = {
            let writer = service.write()?;
            if let Now::Good(loaded) = &now {
                match gather(&writer, loaded) {
                    Ok(found) => status.needs_recovery_key = found.add_notices(&mut notices),
                    Err(failure) => notices.push(failure.text),
                }
            }
            service.repository()?.uncommitted()?
        };
        let repository = service.repository()?;
        status.uncommitted = uncommitted;
        status.visiting = service.visiting()?;
        status.unpushed = repository.unpushed()?;
        status.incoming = repository.incoming_from()?;
        let looks = Looks::read(places);
        status.looked = looks.looked;
        status.newest = looks.newest.filter(|_| !status.incoming.is_empty());
        Ok(())
    };
    // Looking at a folder doesn't make it a repository, unless it is the owner's own profile.
    let looks = service.is_on_the_bus() || places.profile.join(".git").exists();
    if looks && let Err(failure) = git() {
        busy = failure.code == "busy";
        notices.push(failure.text);
    }
    if let Now::Good(loaded) = &now {
        status.pending = builds::pending(service, loaded)?;
        status.restart = builds::restart(places, &status.pending);
    }
    status.firefox = service.firefox.says();
    status.notice = notices.into_iter().next();
    Ok((status, busy))
}

/// The changes with these IDs as a unified diff, or all of them.
pub fn diff(service: &Service, changes: &[String]) -> Result<String> {
    let writer = service.write()?;
    let loaded = service.loaded()?;
    if matches!(service.now(), Now::Good(_)) {
        gather(&writer, &loaded)?;
    }
    Ok(service.repository()?.diff(changes)?)
}

/// Makes a version of these changes, or of all of them. Returns its ID.
pub fn commit(
    service: &Service,
    message: &str,
    changes: &[String],
    from_window: bool,
) -> Result<String> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    let found = gather(&writer, &loaded)?;
    let repository = service.repository()?;
    if !found.not_encrypted.is_empty() {
        // An entry whose file isn't there yet would look on every other computer as if the owner had stored it.
        for change in repository.uncommitted()? {
            let picked = changes.is_empty() || changes.contains(&change.id);
            let Some(entry) = change
                .difference
                .key
                .strip_prefix("files.")
                .filter(|_| picked)
            else {
                continue;
            };
            let of_this = |path: &str| {
                path.strip_prefix(entry)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            };
            if let Some((path, why)) = found.not_encrypted.iter().find(|(path, _)| of_this(path)) {
                return Err(Failure {
                    text: not_encrypted(path, why),
                    ..why.clone()
                });
            }
        }
    }
    let version = repository.commit(message, changes)?;
    service.automatic.committed_by_hand(service, changes);
    if from_window {
        service.automatic.committed(service, &loaded, &version);
    }
    service.names_matter.notify_one();
    service.tell(News::Status);
    Ok(version)
}

// The owner's repository on another computer.

/// `looks.json`: when Doma last looked for new versions in the repository.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Looks {
    looked: Option<String>,
    newest: Option<String>,
}

impl Looks {
    fn read(places: &Places) -> Looks {
        let text = places
            .read_own(&places.state.join("looks.json"))
            .unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn write(&self, places: &Places) -> Result<()> {
        places.write_own(&places.state.join("looks.json"), &serde_json::to_vec(self)?)
    }
}

/// This moment, as the interface wants it.
pub fn timestamp() -> String {
    if let Some(time) = doma_history::standing_clock() {
        return time;
    }
    let now = jiff::ZonedDateTime::now();
    now.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The address of the owner's own repository.
pub fn address(loaded: &Loaded) -> Result<String> {
    let address = loaded.setup.git.private.clone();
    address.ok_or_else(|| Failure::from(doma_history::Error::NoRemote))
}

/// Runs something that uses the network, and stops it when the job is cancelled.
pub async fn on_the_network<T: Send + 'static>(
    service: &Arc<Service>,
    job: &Handle,
    work: impl FnOnce(&Arc<Service>, &Cancel) -> Result<T> + Send + 'static,
) -> Result<T> {
    let cancel = Cancel::new();
    let stops = cancel.clone();
    job.stop.then(move || stops.cancel());
    service.apart(move |service| work(service, &cancel)).await
}

/// Starts a push. Returns the job.
pub fn push(service: &Arc<Service>) -> Result<String> {
    start_push(service, None)
}

pub(crate) fn push_automatically(
    service: &Arc<Service>,
    outgoing: crate::automatic::Outgoing,
) -> Result<String> {
    start_push(service, Some(outgoing))
}

fn start_push(
    service: &Arc<Service>,
    automatic: Option<crate::automatic::Outgoing>,
) -> Result<String> {
    service.loaded()?;
    let service = Arc::clone(service);
    let order = Order::new("push", "Pushing your versions");
    let order = if automatic.is_some() {
        let again = Arc::clone(&service);
        order
            .about("automatic")
            .then(move || again.automatic.push_ended())
    } else {
        order.about("push")
    };
    Ok(Arc::clone(&service.jobs).start(order, |job| async move {
        let done = on_the_network(&service, &job, move |service, cancel| {
            let repository = service.repository()?;
            let address = address(&*service.loaded()?)?;
            let queued = automatic.as_ref().cloned().unwrap_or_else(|| service.automatic.queued());
            let newest = repository.unpushed()?.into_iter().next();
            let outcome = if automatic.is_some() {
                if !queued.for_address(&address) || !service.loaded()?.setup.changes.auto_push || service.visiting()?.is_some() {
                    return Ok(json!({"versions": 0}));
                }
                if repository.strangers_can_read(&address, cancel)? != Some(false) {
                    return Err(Failure::refused("Doma couldn't verify that your repository is private. Check it in Your changes before pushing."));
                }
                // The saved remote ref can be from a different address or the
                // server may have been reset. Check what would actually leave.
                repository.look(&address, cancel)?;
                let loaded = service.loaded()?;
                if !loaded.setup.changes.auto_push || loaded.setup.git.private.as_ref() != Some(&address) {
                    return Ok(json!({"versions": 0}));
                }
                repository.push_known(&address, cancel, &queued.versions)?
            } else {
                repository.push(&address, cancel)?
            };
            match outcome {
                Pushed::Done { versions } => {
                    service.automatic.pushed(service, &address, &queued.versions);
                    let message = match newest {
                        Some(message) => Some(message),
                        None => repository
                            .versions(1)?
                            .into_iter()
                            .next()
                            .map(|v| v.message),
                    };
                    if let Some(message) = message {
                        git_host::note_pushed(&service.places, timestamp(), message)?;
                    }
                    Ok(json!({"versions": versions}))
                }
                Pushed::NeedsChanges => Err(Failure::new(
                    "needs-changes",
                    "Your repository has versions that this computer doesn't have. Get the changes first.",
                )),
            }
        })
        .await;
        if done.is_ok() {
            service.tell(News::Status);
            tidy_later(&service);
        }
        done
    }))
}

/// The same look as for every other push on this computer: `services/push-check`. Doma's own pushes run no hooks, so it is called here.
pub(crate) fn look_for_keys(push: &doma_history::Outgoing<'_>) -> std::result::Result<(), String> {
    use doma_push_check::{Check, Verdict, git::Git, leaving::Leaving, place::Place};
    let git = Git::at(push.git, push.folder);
    let check = Check {
        git: &git,
        place: Place::of(push.address),
        leaving: Leaving {
            new: vec![push.newest.into()],
            there: push.there.map(String::from).into_iter().collect(),
            known: Vec::new(),
        },
        limits: Default::default(),
        github: "https://github.com",
        gone: push.cancel.closes().ok(),
        is_git_push: false,
    };
    match check.run() {
        Verdict::Go(note) => {
            if let Some(note) = note {
                tracing::info!("{note}");
            }
            Ok(())
        }
        Verdict::Stop(why) => Err(why),
    }
}

/// Lets Git make its own files smaller, in a quiet moment and at most once while the service runs.
fn tidy_later(service: &Arc<Service>) {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    let service = Arc::clone(service);
    tokio::spawn(async move {
        let tidied = service
            .apart(|service| Ok(service.repository()?.tidy()?))
            .await;
        if let Err(failure) = tidied {
            tracing::warn!("{failure}");
        }
    });
}

/// Looks for new versions in the repository. Returns the job.
pub fn look_there(service: &Arc<Service>) -> Result<String> {
    service.loaded()?;
    let service = Arc::clone(service);
    let order = Order::new("look", "Looking for changes in your repository").about("look");
    Ok(Arc::clone(&service.jobs).start(order, |job| async move {
        look_now(&service, &job)
            .await
            .map(|versions| json!({"versions": versions}))
    }))
}

/// Looks, and returns how many versions are new.
pub async fn look_now(service: &Arc<Service>, job: &Handle) -> Result<u32> {
    let found = on_the_network(service, job, |service, cancel| {
        let repository = service.repository()?;
        let address = address(&*service.loaded()?)?;
        let from = repository.look(&address, cancel)?;
        let newest = match from.is_empty() {
            true => None,
            false => newest(service),
        };
        let looks = Looks {
            looked: Some(timestamp()),
            newest,
        };
        looks.write(&service.places)?;
        Ok(from.iter().map(|from| from.versions).sum())
    })
    .await?;
    service.tell(News::Status);
    Ok(found)
}

/// When the newest version was made that isn't here yet.
fn newest(service: &Service) -> Option<String> {
    let newest = || -> Result<Option<String>> {
        let writer = service.write()?;
        if let Now::Good(loaded) = service.now() {
            gather(&writer, &loaded)?;
        }
        let incoming = service
            .repository()?
            .incoming(&*others::key_holder(service))?;
        Ok(incoming
            .versions
            .into_iter()
            .map(|version| version.time)
            .next())
    };
    newest().unwrap_or_else(|failure| {
        tracing::warn!("Nobody knows when the newest version was made: {failure}");
        None
    })
}

/// Takes a change back out of the profile, for a program on the bus. `change` is the ID of an uncommitted change, or the key
/// of a setting that isn't active yet and is committed already.
pub async fn undo(service: &Arc<Service>, caller: &Caller, change: &str) -> Result<()> {
    let mut agreed = match caller.is_trusted(&service.places).await {
        true => Agreed::ToAll,
        false => Agreed::To(Vec::new()),
    };
    // As in [`own::apply`](crate::own::apply), asked twice at most.
    for _ in 0..3 {
        let (change, to) = (change.to_owned(), agreed.clone());
        let done = service.apart(move |service| take_back(service, &change, &to));
        let Some(apps) = done.await? else {
            return Ok(());
        };
        let is_about = |what: &str| apps.iter().any(|one| one.key.starts_with(what));
        let wants = match () {
            () if is_about(ANSWERS_KEY) => "take back what you have answered about an app".into(),
            () if is_about(FIREFOX_KEY) => "take back what has changed in Firefox".into(),
            () => apps::in_the_question(&apps),
        };
        caller
            .confirm(&service.places, &wants, apps.clone())
            .await?;
        agreed = Agreed::To(apps);
    }
    Err(Failure::new(
        "changed",
        "Your profile keeps changing while Doma asks you. Nothing was saved. Try again.",
    ))
}

/// Returns the apps that the owner has to agree to first. Then nothing has changed.
pub(crate) fn take_back(
    service: &Service,
    change: &str,
    agreed: &Agreed,
) -> Result<Option<Vec<Difference>>> {
    let writer = service.write()?;
    // The repository compares what is on the disk, and somebody may have written that a moment ago.
    writer.reload();
    let loaded = writer.loaded()?;
    gather(&writer, &loaded)?;
    let repository = service.repository()?;
    let uncommitted = repository.uncommitted()?;
    let found = uncommitted
        .iter()
        .find(|known| known.id == change)
        .or_else(|| {
            uncommitted
                .iter()
                .find(|known| known.difference.key == change)
        });
    let key = found.map_or(change, |found| &found.difference.key);
    let mut asks = apps::at_once(&service.places, the_other_way(&loaded, key, found));
    // Going back can give an app a right again that the owner has taken away.
    let answer = found.filter(|found| found.difference.key.starts_with(ANSWERS_KEY));
    asks.extend(answer.map(|found| Difference {
        sensitive: true,
        ..found.difference.clone()
    }));
    // And it can open something in Firefox again.
    let in_firefox = found.filter(|found| firefox::is_about(found));
    let in_firefox = in_firefox.map(|found| repository.if_undone(std::slice::from_ref(&found.id)));
    let in_firefox = in_firefox.transpose()?;
    let opens = in_firefox.as_ref().map(firefox::openings);
    let opens = opens.unwrap_or_default();
    asks.extend(opens.iter().cloned());
    if let Agreed::To(agreed) = agreed
        && asks.iter().any(|one| !agreed.contains(one))
    {
        return Ok(Some(asks));
    }
    if let Some(found) = found {
        match edited_file(found) {
            Some(path) => {
                let is_owner = matches!(agreed, Agreed::ToAll | Agreed::Window(_));
                undo_file(&writer, &loaded, &repository, found, path, is_owner)?;
            }
            None => drop(repository.undo(std::slice::from_ref(&found.id))?),
        }
        writer.reload();
        crate::answers::settle_after_a_click(&writer)?;
        match in_firefox {
            // Whoever isn't a window has shown it in the question, if there was something to show.
            Some(moved) if !matches!(agreed, Agreed::To(_)) || !opens.is_empty() => {
                // All bookmarks are one change. So these are those of the last version, whatever was waiting in the file.
                let from = Texts {
                    bookmarks: String::new(),
                    ..moved.from
                };
                firefox::clicked(&writer, &Moved { from, ..moved });
            }
            _ => firefox::look(&writer),
        }
        service.protected.after_a_click();
        service.tell(News::Status);
        return Ok(None);
    }
    let changes = builds::back(service, &loaded, change)?;
    drop(writer);
    match changes {
        builds::Back::Changes(changes) => {
            crate::own::change(service, &changes, &Agreed::ToAll)?;
        }
        builds::Back::Lock(lock) => {
            let writer = service.write()?;
            write_whole(&service.places.active().join("flake.lock"), &lock)?;
            writer.reload();
        }
    }
    service.tell(News::Status);
    Ok(None)
}

/// What taking back a change of an app would do on this computer.
fn the_other_way(loaded: &Loaded, key: &str, change: Option<&Uncommitted>) -> Vec<Difference> {
    let Some(app) = key.strip_prefix("software.apps.") else {
        return Vec::new();
    };
    let computers = change.map_or(&[][..], |change| &change.difference.computers);
    if !computers.is_empty() && !computers.contains(&loaded.computer) {
        return Vec::new();
    }
    let mut after = loaded.setup.clone();
    let apps = &mut after.software.apps;
    let count = apps.len();
    apps.retain(|known| known != app);
    if apps.len() == count {
        apps.push(app.to_owned());
    }
    differences(&loaded.setup, &after)
}

/// The path of a file in the home folder, if a change is about its content and not about a line in the profile.
fn edited_file(change: &Uncommitted) -> Option<&str> {
    let path = change.difference.key.strip_prefix("files.")?;
    let only_content = change.files.iter().all(|file| !file.ends_with(".toml"));
    (only_content && !change.files.is_empty()).then_some(path)
}

/// Puts a file in the home folder back as it was in the last version. What was in it stays in History, in the version
/// that [`Repository::undo`] makes.
///
/// A protected file changes only if the owner clicks here and has included it with a click, too. If they haven't, its copy never follows the
/// file. Then this is about what somebody else has done to the copy, and only that is taken back.
fn undo_file(
    writer: &Writer,
    loaded: &Loaded,
    repository: &Repository,
    change: &Uncommitted,
    path: &str,
    is_owner: bool,
) -> Result<()> {
    let places = &writer.service.places;
    let held = Held::now(writer.service);
    let is_protected = held.at(places, path).is_some();
    if is_protected && held.is_included(places, path) && !is_owner {
        return Err(Failure::denied(format!(
            "{path} is protected, so only you can put it back, in Your changes."
        )));
    }
    let said = change.difference.text.strip_prefix(path);
    if said.is_some_and(|how| how.starts_with(" added")) {
        return Err(Failure::refused(format!(
            "{path} is new, so there is nothing to go back to. Delete it in Explorer, or take the tick away from \
             Include in repository."
        )));
    }
    let now = || Stamp::of(&places.at_home(path));
    let before = now();
    // Whatever was written until this moment is in the version that keeps it.
    gather(writer, loaded)?;
    // Undo makes a version of what is there now, so this is the one before that.
    let last = match is_protected {
        true => repository.versions(0)?.into_iter().find(|one| one.current),
        false => None,
    };
    repository.undo(std::slice::from_ref(&change.id))?;
    if now() != before {
        return Err(Failure::refused(format!(
            "{path} was changed again just now, so it stays as it is."
        )));
    }
    for stored in &change.files {
        if places.active().join(stored).symlink_metadata().is_err() {
            continue;
        }
        match is_protected {
            false => arrivals::back_in_place(places, path, stored, &held.closed)?,
            true if held.is_included(places, path) => {
                if let Some(last) = &last {
                    arrivals::back_from_a_version(places, repository, &last.id, path, stored)?;
                }
            }
            true => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_status_is_never_told_again() {
        let keeper = Keeper::default();
        let status = Status::default();
        keeper.keep(0, &status);
        assert!(keeper.last().is_some());

        // A version was activated. Two programs ask at once, and the second must not get what the first one waits to
        // replace.
        keeper.is_stale();
        let changes = keeper.known().changes;
        assert!(keeper.last().is_none());

        // Something changes while the first one still looks.
        keeper.is_stale();
        keeper.keep(changes, &status);
        assert!(keeper.last().is_none());
        let changes = keeper.known().changes;
        keeper.keep(changes, &status);
        assert!(keeper.last().is_some());
    }
}

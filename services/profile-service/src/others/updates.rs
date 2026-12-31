//! Updates: looking for newer versions, and once the owner wants them, downloading them, trying them out and taking them into
//! the profile (docs/DESIGN.md, "Doma Update"). What makes an update is the work of `doma-updates`.
//!
//! The owner may be on the internet through a phone. So a look only asks what is new, and everything large waits for a click.

use super::nix;
use crate::apps::{self, Exactly};
use crate::builds::{self, Running};
use crate::caller::Caller;
use crate::flathub;
use crate::jobs::{Handle, Order};
use crate::places::Places;
use crate::service::{Loaded, News, Now, Service};
use crate::{Failure, Result, sets};
use doma_bus::types::{JobState, Pending, PendingState, Prepared, Update, Updates};
use doma_profile::{Change, is_official_build};
use doma_snapshot::{Build, DOMA_SOURCE, Manifest, Snapshot};
use doma_updates::Catalog;
use doma_updates::flathub::{Newer, Newest};
use doma_updates::updates::trial::{self, Bench};
use doma_updates::updates::{self, Error, Found, Inside, Internet, Now as Versions, Watch};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const LOCK: &str = "flake.lock";

/// After signing in or waking up, the computer belongs to its owner for a while.
const FIRST: Duration = Duration::from_secs(10 * 60);

/// How long a computer that stays on waits until it asks again whether a look is due.
const AGAIN: Duration = Duration::from_secs(24 * 60 * 60);

impl From<Error> for Failure {
    fn from(error: Error) -> Failure {
        let code = match &error {
            Error::Offline(_) => "not-reachable",
            Error::Missing(_) => "not-found",
            Error::Refused(_) => "refused",
            Error::Unfinished => "unfinished",
            Error::Changed => "changed",
            Error::Full => "disk-full",
            Error::Cancelled => return Failure::cancelled(),
            Error::Failed(_) | Error::Io { .. } => "failed",
        };
        Failure::new(code, error.to_string())
    }
}

impl Watch for Handle {
    fn say(&self, text: &str, percent: Option<u8>) {
        Handle::say(self, text, percent);
    }
    fn is_cancelled(&self) -> bool {
        self.stop.is_set()
    }
    fn when_cancelled(&self, what: Box<dyn FnOnce() + Send>) {
        self.stop.then(what);
    }
}

pub(crate) fn folders(places: &Places) -> updates::Places {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let cache = cache.filter(|cache| cache.is_absolute());
    updates::Places {
        state: places.state.clone(),
        cache: cache
            .unwrap_or_else(|| places.home.join(".cache"))
            .join("doma"),
        shipped: super::shipped(places, ""),
    }
}

/// The profile's versions, and the apps of all its computers.
struct Present {
    loaded: Arc<Loaded>,
    folder: Option<String>,
    lock: Option<Vec<u8>>,
    apps: Vec<String>,
    /// What the running system is made of.
    running: Inside,
}

impl Present {
    fn of(service: &Service) -> Result<Present> {
        let loaded = service.loaded()?;
        let lock = match std::fs::read(service.places.active().join(LOCK)) {
            Ok(lock) => Some(lock),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(Failure::io(LOCK)(error)),
        };
        let apps = crate::own::apps(&loaded)?.into_keys().collect();
        Ok(Present {
            loaded,
            folder: super::local_build(&service.places),
            lock,
            apps,
            running: Inside::default(),
        })
    }

    /// The same, and with a look into the running system. Without it, only apps are compared.
    fn with_the_system(service: &Service, nix: &Path) -> Result<Present> {
        let mut paths = vec![service.places.system.clone()];
        paths.extend(sets::present(&service.places).map(|set| set.path));
        let running = updates::inside(nix, &paths).unwrap_or_else(|error| {
            tracing::warn!("Nobody knows what the running system is made of: {error}");
            Inside::default()
        });
        Ok(Present {
            running,
            ..Present::of(service)?
        })
    }

    fn versions(&self) -> Versions<'_> {
        Versions {
            build: self.build(),
            lock: self.lock.as_deref(),
            apps: &self.apps,
            here: &self.loaded.setup.software.apps,
            running: &self.running,
        }
    }

    fn build(&self) -> &str {
        self.folder.as_deref().unwrap_or(&self.loaded.setup.build)
    }
}

/// Makes Software show the versions that the profile has now. Called after its lock file has changed.
pub fn settle(places: &Places) {
    let settle = || -> Result<()> {
        let path = places.active().join(LOCK);
        let lock = std::fs::read(&path).map_err(Failure::io(&path))?;
        Ok(updates::settle(&lock, &folders(places))?)
    };
    if let Err(failure) = settle() {
        tracing::warn!("The app catalog stays as it was: {failure}");
    }
}

/// Once a day, and some time after the computer wakes up: looks for updates if the last look was long ago, and clears away
/// versions whose days are over. Whoever never signs out has old versions, too. Never ends.
pub async fn follow(service: Arc<Service>) {
    let sleeps = match service.system_bus().await.cloned() {
        Some(bus) => crate::arrivals::sleeps(&bus)
            .await
            .inspect_err(|error| tracing::warn!("Nobody says when the computer wakes up: {error}"))
            .ok(),
        None => None,
    };
    let woke = Woke(sleeps);
    now_and_then(woke, || async {
        if let Err(failure) = crate::upkeep::tidy(&service).await {
            tracing::warn!("Old versions are still on the disk: {failure}");
        }
        if let Err(failure) = look_if_due(&service).await {
            tracing::info!("Doma didn't look for updates: {failure}");
        }
    })
    .await;
}

async fn look_if_due(service: &Arc<Service>) -> Result<()> {
    if service.is_metered().await || service.jobs.is_running("update") {
        // The owner can still click.
        return Ok(());
    }
    if !matches!(service.now(), Now::Good(_)) || nix::nix(&service.places).is_err() {
        // Without Nix there is nothing that an update could change.
        return Ok(());
    }
    let is_due =
        |service: &Arc<Service>| {
            let found = Found::load(&folders(&service.places));
            // On a visit, the versions are those of another day.
            Ok(service.visiting()?.is_none()
                && updates::is_due(found.as_ref(), jiff::Timestamp::now()))
        };
    if service.apart(is_due).await? {
        look_and(service, true).await?;
    }
    Ok(())
}

/// Tells the owner in a balloon that there are new versions. A click opens Doma Update.
async fn tell_the_owner(service: &Service, count: usize) {
    let text = match count {
        1 => "1 update is ready.".to_owned(),
        n => format!("{n} updates are ready."),
    };
    let hints = HashMap::from([
        ("desktop-entry", zbus::Variant::from("updates")),
        ("x-doma-address", "doma:updates/".into()),
    ]);
    let actions: [&str; 0] = [];
    let body = (
        "Doma Update",
        0u32,
        "updates",
        "Doma Update",
        text,
        &actions[..],
        hints,
        -1i32,
    );
    let call = async {
        let call = service.session_bus()?.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        );
        call.await?;
        Ok::<(), Failure>(())
    };
    if let Err(failure) = call.await {
        tracing::info!("Nobody was told about the updates: {failure}");
    }
}

/// Tells when the computer has woken up.
struct Woke(Option<zbus::MessageStream>);

impl Woke {
    async fn next(&mut self) {
        while let Some(Some(message)) = match &mut self.0 {
            Some(sleeps) => Some(sleeps.next().await),
            None => None,
        } {
            let begins = message.and_then(|message| message.body().deserialize::<bool>());
            if begins.is_ok_and(|begins| !begins) {
                return;
            }
        }
        std::future::pending().await
    }
}

async fn now_and_then<Work: Future<Output = ()>>(mut woke: Woke, work: impl Fn() -> Work) {
    let mut wait = FIRST;
    loop {
        tokio::select! {
            () = tokio::time::sleep(wait) => {
                work().await;
                wait = AGAIN;
            }
            // By then, there is a network again, too.
            () = woke.next() => wait = FIRST,
        }
    }
}

/// What the last look found. Asks nobody.
pub async fn known(service: &Arc<Service>) -> Result<Updates> {
    let known = |service: &Arc<Service>| {
        if matches!(service.now(), Now::Nothing) {
            return Ok(Updates::default());
        }
        let found = Found::load(&folders(&service.places));
        let present = Present::of(service)?;
        let mut shown = found.map_or_else(Updates::default, |found| {
            found.shown(present.build(), present.lock.as_deref())
        });
        shown.from_folder = present.folder.is_some();
        let newest = flathub::newest(service, &present.loaded);
        shown.notes = newest.notes();
        if !newest.list.is_empty() {
            shown.list.extend(newest.lines());
            // Nobody knows the size of theirs before.
            shown.at_least = shown.at_least.or(shown.download.take());
        }
        Ok(shown)
    };
    service.apart(known).await
}

/// Looks for security fixes and newer versions. Returns the ID of the job, which takes a few seconds and downloads nothing
/// but the answer.
pub async fn look(service: &Arc<Service>) -> Result<String> {
    look_and(service, false).await
}

/// `tell`: nobody has asked for it, so the owner hears of something new.
async fn look_and(service: &Arc<Service>, tell: bool) -> Result<String> {
    // Without a profile there is nothing to update, and nobody has to wait to hear that.
    service.loaded()?;
    let order = Order::new("look-for-updates", "Looking for updates").about("updates");
    let service = Arc::clone(service);
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let watch = handle.clone();
        let looking = service.apart(move |service| {
            let places = &service.places;
            let at = jiff::Timestamp::now();
            let before = Found::load(&folders(places));
            let found = if let Some(found) = in_folder(service, at, &watch)? {
                found.save(&folders(places))?;
                found
            } else {
                let nix = nix::nix(places)?.places.nix.join("nix");
                let present = Present::with_the_system(service, &nix)?;
                let world = Internet::new("git".into(), nix, places.state.clone());
                updates::look(&present.versions(), at, &folders(places), &world, &watch)?
            };
            let is_new = found.is_worth_telling(before.as_ref());
            Ok((found.list.len(), is_new, found.folder_snapshot.is_some()))
        });
        let looked = handle.unless_cancelled(looking).await;
        // Flathub is asked as well if somebody else has a bad day. But what is new in a folder is said at once, and without a network
        // nobody answers.
        let (more, is_more) = match &looked {
            Ok((_, _, true)) => (flathub::count(&service)?, false),
            Err(failure) if failure.is_cancelled() || failure.code == "not-reachable" => (0, false),
            _ => flathub::look_for_newer(&service, &handle).await?,
        };
        service.tell(News::Status);
        let (count, is_new, _) = looked?;
        // Several of these apps get a new version each week, so only the first of them is worth a balloon.
        if tell && (is_new || is_more && count == 0) {
            tell_the_owner(&service, count + more).await;
        }
        Ok(json!({"updates": count + more}))
    }))
}

/// Compare only Doma itself. Profile edits and changes to Git's own files don't make a newer Doma.
/// A local fix goes first, so even a package server that doesn't answer can't delay it.
fn in_folder(service: &Service, at: jiff::Timestamp, watch: &Handle) -> Result<Option<Found>> {
    let places = &service.places;
    let Some(folder) = super::local_build(places) else {
        return Ok(None);
    };
    watch.say("Checking the Doma folder", None);
    let present = Present::of(service)?;
    let snapshot = builds::freeze(service, &places.active(), &present.loaded)?;
    let next = snapshot.manifest()?;
    watch.check()?;
    if next.build != Build::Folder || present.build() != folder {
        return Err(Error::Changed.into());
    }
    let same = running_source(places, &next)?;
    if same && present.lock.is_some() {
        return Ok(None);
    }
    let mut found = Found::new(at.to_string(), &folder, present.lock.as_deref());
    if !same {
        found.folder_snapshot = Some(snapshot.id);
        found.list.push(Update {
            name: "doma".into(),
            title: "Doma".into(),
            from: "Running".into(),
            to: "Folder".into(),
            text: Some(folder_offer(&snapshot.setup)),
            ..Update::default()
        });
    }
    Ok(Some(found))
}

fn folder_offer(setup: &doma_profile::Setup) -> String {
    use doma_profile::BuildMode;
    let mode = setup
        .build_server
        .as_ref()
        .filter(|s| s.enabled)
        .map(|s| s.mode);
    let where_to = match mode {
        Some(BuildMode::Remote) => "on your paired build server",
        Some(BuildMode::Local) => "on the local build server",
        _ => "on this computer",
    };
    format!("Doma has changed in its folder. Install compiles it {where_to}.")
}

fn running_source(places: &Places, next: &Manifest) -> Result<bool> {
    let current = places.recorded("snapshot.json");
    let running: Manifest =
        serde_json::from_slice(&std::fs::read(&current).map_err(Failure::io(&current))?)?;
    let source = |(name, _): &(&String, &_)| Path::new(name).starts_with(DOMA_SOURCE);
    Ok(running.build == Build::Folder
        && running
            .files
            .iter()
            .filter(source)
            .eq(next.files.iter().filter(source)))
}

/// Install means the contents of the chosen folder at the click. Everything outside the source
/// still has to match the check. Only the snapshot frozen here goes to the builder and the switch.
fn folder_at_click(
    service: &Service,
    offer: &Found,
    checked: &str,
) -> Result<Option<builds::Wanted>> {
    let places = &service.places;
    let wanted = builds::wanted(service)?;
    let present = Present::of(service)?;
    let Some(folder) = &present.folder else {
        return Err(Error::Changed.into());
    };
    offer.can_be_taken(folder, present.lock.as_deref())?;
    // The choice may have changed and changed back while the snapshot was being frozen.
    if wanted.snapshot.build_folder.as_deref() != Some(folder.as_str()) {
        return Err(Error::Changed.into());
    }
    let next = wanted.snapshot.manifest()?;
    if next.build != Build::Folder {
        return Err(Error::Changed.into());
    }
    if next.id != checked {
        let before = Snapshot::open(&places.snapshots(), checked)?.manifest()?;
        let profile = |(name, _): &(&String, &_)| !Path::new(name).starts_with(DOMA_SOURCE);
        if before.build != next.build
            || before.schema != next.schema
            || before.entry != next.entry
            || before.format != next.format
            || !before
                .files
                .iter()
                .filter(profile)
                .eq(next.files.iter().filter(profile))
        {
            return Err(Error::Changed.into());
        }
    }
    Ok((!running_source(places, &next)?).then_some(wanted))
}

/// Makes the lock file fit the Doma build that the profile names. Whoever chooses another build only changes its name, and
/// the lock file still says what the one before is made of. Returns whether it is another one now.
pub async fn pin_build(service: &Arc<Service>, handle: &Handle) -> Result<bool> {
    let watch = handle.clone();
    let made = service.apart(move |service| {
        let places = &service.places;
        let present = Present::of(service)?;
        let Some(lock) = &present.lock else {
            return Ok(None);
        };
        // A visit shows what was, and the source in a folder is what counts there.
        if service.visiting()?.is_some() || super::local_build(places).is_some() {
            return Ok(None);
        }
        let running = Running::read(places, &present.loaded)?;
        let wanted = Running::of(places, &places.active(), &present.loaded);
        let only_renamed = running.setup.build != wanted.setup.build && running.lock == wanted.lock;
        if !only_renamed && updates::is_for(present.build(), lock) {
            return Ok(None);
        }
        // Without Nix, there is nobody who builds anything either.
        let Some(world) = super::calls::internet(places) else {
            return Ok(None);
        };
        watch.say("Finding out what this Doma is made of", None);
        match updates::lock_for(present.build(), lock, &world, &watch) {
            Ok(lock) => Ok(Some((present, lock))),
            // Any other build brings its source, and with it the versions it was made with.
            Err(error)
                if !is_official_build(present.build()) && !matches!(error, Error::Cancelled) =>
            {
                tracing::warn!("The profile doesn't say which commit of Doma it uses: {error}");
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    });
    let Some((before, lock)) = handle.unless_cancelled(made).await? else {
        return Ok(false);
    };
    let write = move |service: &Arc<Service>| {
        let writer = service.write()?;
        writer.loaded()?;
        let now = Present::of(service)?;
        if (now.build(), &now.lock) != (before.build(), &before.lock) {
            return Err(Error::Changed.into());
        }
        super::use_here::write(&service.places.active().join(LOCK), &lock)?;
        writer.reload();
        settle(&service.places);
        Ok(true)
    };
    service.apart(write).await
}

/// Builds the whole system with the new versions, and starts what is in it.
async fn test(
    service: &Arc<Service>,
    nix: &doma_activation_helper::nix::Nix,
    found: &Found,
    present: &Present,
    handle: &Handle,
) -> std::result::Result<trial::Tried, Error> {
    let places = &service.places;
    let folders = folders(places);
    let catalog = Catalog::newest(&folders.shipped, &folders.cache);
    let catalog = catalog
        .inspect_err(|error| tracing::warn!("There is no app catalog: {error}"))
        .ok();
    let key = crate::places::git_key(places);
    let machine = builds::machine(places, &present.loaded);
    let set = sets::present(places).map(|set| set.path);
    let bench = Bench {
        nix,
        profile: &places.active(),
        machine: &machine,
        state: &places.state,
        ssh_key: key.exists().then_some(key.as_path()),
        running: &places.system,
        apps: set.as_deref(),
        catalog: catalog.as_ref(),
    };
    let guarded = async |snapshot: &Snapshot| {
        // This offer was for packages only. Edits in the meantime need a
        // fresh look and an explicit Folder install, even if the server is on.
        let frozen = snapshot.clone();
        let same = service
            .apart(move |service| running_source(&service.places, &frozen.manifest()?))
            .await
            .map_err(|failure| Error::Failed(failure.text))?;
        if !same || snapshot.build_folder != present.folder {
            return Err(Error::Changed);
        }
        // Reuse the installed Cargo inputs. The helper independently checks
        // the frozen source against the running system before assembling.
        let prepared = builds::prepare(service, handle, snapshot, &machine)
            .await
            .map_err(|failure| Error::Failed(failure.text))?;
        let system = PathBuf::from(prepared.system);
        let (_, set) = sets::checked_folder(&system, &snapshot.setup.software.apps)
            .map_err(|failure| Error::Failed(failure.text))?;
        Ok((system, set.path))
    };
    tokio::select! {
        tried = trial::try_with_folder(&bench, found, found.may_compile(), handle, guarded) => tried,
        () = handle.stop.set() => Err(Error::Cancelled),
    }
}

/// Gets the new versions, because the owner wants them: downloads them, tries them out, and takes them into the profile, as
/// a change like any other. Returns the ID of the job. Until its last moment nothing has changed, and it can be stopped.
pub async fn take(service: &Arc<Service>) -> Result<String> {
    get(service, None, None).await
}

/// The same, and activates them. `known` are the keys of the changes that the owner knows to take effect with them.
pub async fn install(
    service: &Arc<Service>,
    caller: &Caller,
    known: Vec<String>,
) -> Result<String> {
    let waiting = |service: &Arc<Service>| {
        let loaded = service.loaded()?;
        let mut waiting = builds::not_active(&service.places, &loaded)?;
        waiting.extend(apps::not_active(&service.places, &loaded));
        Ok(waiting)
    };
    let differences = service.apart(waiting).await?;
    caller
        .confirm(&service.places, "install new versions", differences)
        .await?;
    get(
        service,
        Some(known),
        caller.origin(&service.places, "").await,
    )
    .await
}

/// Doma Update lists the build and lock as part of the update itself. Only
/// unrelated changes need to appear in the extra keys shown before Install.
fn known_change(one: &Pending, known: &[String]) -> bool {
    let key = &one.difference.key;
    one.app_of_the_set().is_some()
        || matches!(key.as_str(), "lock" | "build")
        || known.contains(key)
}

/// System Properties records the Folder choice before it starts preparing
/// it. Install can arrive during that preparation. Wait without holding the
/// profile writer, and never turn a failure or cancellation into a retry.
async fn joined_switch(
    service: &Service,
    handle: &Handle,
    id: &str,
    wanted: &builds::Wanted,
) -> Result<Value> {
    handle.wait("Waiting for System Properties to finish changing Doma");
    handle
        .unless_cancelled(async {
            service.jobs.until(|jobs| !jobs.goes_on(id)).await;
            service.jobs.get(id)
        })
        .await
        .and_then(|job| match job.state {
            JobState::Done => {
                let result = job.result.unwrap_or_default();
                if result["snapshot"] != wanted.snapshot.id || !result["needs-restart"].is_boolean()
                {
                    return Err(Error::Changed.into());
                }
                Ok(result)
            }
            JobState::Cancelled => Err(Failure::cancelled()),
            _ => Err(Failure::new(
                job.code.unwrap_or_else(|| "failed".into()),
                job.error
                    .unwrap_or_else(|| "Doma couldn't change its source.".into()),
            )),
        })
}

async fn get(
    service: &Arc<Service>,
    known: Option<Vec<String>>,
    source: Option<crate::automatic::Window>,
) -> Result<String> {
    service.loaded()?;
    let switching = service.jobs.running("use");
    let order = Order::new("update", "Getting the new versions").about("update");
    let service = Arc::clone(service);
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let (mut found, newest) = handle.unless_cancelled(service.apart(wanted)).await?;
        if let Some(found) = &mut found
            && let Some(snapshot) = found.folder_snapshot.clone()
        {
            let Some(known) = known else {
                return Err(Failure::refused(
                    "Install the changes from the folder in Doma Update.",
                ));
            };
            let switching = switching.or_else(|| service.jobs.running("use"));
            let offer = found.clone();
            let check = service.apart(move |service| {
                let loaded = service.loaded()?;
                let pending = builds::pending(service, &loaded)?;
                if !pending.iter().all(|one| known_change(one, &known)) {
                    return Err(Error::Changed.into());
                }
                folder_at_click(service, &offer, &snapshot)
            });
            let switched = if let Some(wanted) = handle.unless_cancelled(check).await? {
                if let Some(id) = switching {
                    joined_switch(&service, &handle, &id, &wanted).await?
                } else {
                    let apps = wanted.snapshot.setup.software.apps.clone();
                    let (prepared, set) =
                        builds::install_folder(&service, &handle, &wanted).await?;
                    super::calls::switch_to(&service, &handle, true, apps, wanted, prepared, set)
                        .await?
                }
            } else {
                // The edits were undone after the check.
                json!({"needs-restart": false})
            };
            let folders = folders(&service.places);
            if Found::load(&folders).is_some_and(|now| now.is_the_same_offer(found)) {
                found.folder_snapshot = None;
                found.list.clear();
                found.save(&folders)?;
            }
            // The new Doma runs. Whatever is wrong with an app from Flathub is said by itself.
            let (apps, _) = flathub::fetch(&service, &handle, newest).await?;
            if !apps.is_empty() {
                let its = apps.clone();
                let writing =
                    service.apart(move |service| write(service, None, &its, None, source));
                writing.await?;
                flathub::arrive(&service, &apps).await;
            }
            service.tell(News::Status);
            return Ok(switched);
        }
        let mut failed = None;
        if let Some(untested) = found.take_if(|found| found.needs_test()) {
            match try_out(&service, untested, &handle).await {
                Ok(tried) => found = Some(tried),
                Err(failure) if failure.is_cancelled() || newest.list.is_empty() => {
                    return Err(failure);
                }
                // The apps from Flathub are new without the system, and a browser mustn't wait for it.
                Err(failure) => failed = Some(failure).filter(|failure| failure.code != "refused"),
            }
        }
        let (apps, trouble) = flathub::fetch(&service, &handle, newest).await?;
        service.tell(News::Status);
        if found.is_none()
            && apps.is_empty()
            && let Some(failure) = failed.take().or(trouble)
        {
            // There was nothing else.
            return Err(failure);
        }
        let is_system = found.is_some();
        let ready = match found.as_ref().and_then(Found::snapshot) {
            Some(snapshot) => make_ready(&service, snapshot, &handle).await?,
            None => None,
        };
        handle.keeps_going("Doma is writing the new versions into your profile.")?;
        let its = apps.clone();
        let writing =
            service.apart(move |service| write(service, found.as_ref(), &its, ready, source));
        let files = writing.await?;
        if !apps.is_empty() {
            handle.say("Installing the apps from Flathub", None);
            flathub::arrive(&service, &apps).await;
        }
        // The lock file isn't one of the files that make up the setup, so nobody else would say so.
        service.tell(News::Status);
        if let Some(failure) = failed {
            return Err(failure);
        }
        let mut result = json!({"files": files});
        if let Some(known) = known.filter(|_| is_system)
            && let Some(job) = go_on(&service, &known).await
        {
            result["activate"] = json!(job);
        }
        Ok::<Value, Failure>(result)
    }))
}

/// Builds the new versions and starts what is in them. Fails if they don't work together, and notes why.
async fn try_out(service: &Arc<Service>, found: Found, handle: &Handle) -> Result<Found> {
    let nix = nix::nix(&service.places)?;
    let (mut found, present) = prepare(service, &nix, found, handle).await?;
    let result = test(service, &nix, &found, &present, handle).await;
    handle.check()?;
    trial::note(&mut found, &result);
    // Another look may have found something else in the meantime.
    let folders = folders(&service.places);
    if Found::load(&folders).is_some_and(|now| now.is_the_same_offer(&found)) {
        found.save(&folders)?;
    }
    service.tell(News::Status);
    match result {
        Ok(_) => Ok(found),
        Err(Error::Refused(why)) => {
            let text = format!("The new versions don't work together yet. {why}");
            Err(Failure::new("not-together", text))
        }
        Err(error) => Err(error.into()),
    }
}

/// Activates what was just taken into the profile. `None` if that has to wait for the owner, such as because something else
/// was changed meanwhile that would take effect with it.
async fn go_on(service: &Arc<Service>, known: &[String]) -> Option<String> {
    let built = |service: &Arc<Service>| {
        let pending = builds::pending(service, &*service.loaded()?)?;
        Ok(pending)
    };
    let pending = service.apart(built).await;
    let pending = pending
        .inspect_err(|failure| tracing::warn!("The new versions wait for the owner: {failure}"))
        .ok()?;
    // Apps don't wait for a click, and the rest takes effect together.
    if !pending.iter().all(|one| known_change(one, known)) {
        return None;
    }
    let built = pending
        .iter()
        .find(|one| one.state == PendingState::Built)?;
    let done = builds::activate_as_agreed(service, built.snapshot.as_ref()?).await;
    done.inspect_err(|failure| tracing::warn!("The new versions wait for the owner: {failure}"))
        .ok()
}

/// What the owner wants, if it can be had: new versions of Doma and what it is made of, and those of apps from Flathub. Never neither.
fn wanted(service: &Arc<Service>) -> Result<(Option<Found>, Newest)> {
    let writer = service.write()?;
    // Also refuses on a visit, and while the profile has a mistake in it.
    let loaded = writer.loaded()?;
    // Without NixOS underneath, this notes down which versions are running before they change.
    builds::not_active(&service.places, &loaded)?;
    let present = Present::of(service)?;
    let newest = flathub::newest(service, &loaded);
    let found = Found::load(&folders(&service.places)).ok_or_else(|| {
        Failure::refused("Doma hasn't looked for updates yet. Look for them first.")
    });
    let found = found.and_then(|found| {
        found.can_be_taken(present.build(), present.lock.as_deref())?;
        Ok(found)
    });
    match found {
        Err(failure) if newest.list.is_empty() => Err(failure),
        found => Ok((found.ok(), newest)),
    }
}

/// Downloads what the new versions are made of, unless that is here already.
async fn prepare(
    service: &Arc<Service>,
    nix: &doma_activation_helper::nix::Nix,
    mut found: Found,
    handle: &Handle,
) -> Result<(Found, Present)> {
    let (program, watch) = (nix.places.nix.join("nix"), handle.clone());
    let work = service.apart(move |service| {
        let places = &service.places;
        let present = Present::with_the_system(service, &program)?;
        let world = Internet::new("git".into(), program, places.state.clone());
        let versions = present.versions();
        updates::prepare(&versions, &mut found, &folders(places), &world, &watch)?;
        Ok((found, present))
    });
    let done = handle.unless_cancelled(work).await?;
    // What they change is known exactly now.
    service.tell(News::Status);
    Ok(done)
}

/// What was tried out, ready to be activated.
struct Ready {
    snapshot: String,
    prepared: Prepared,
}

/// Has the activation helper make the tried system ready as well. That is the last thing that takes a while, and like all
/// before it, it can still be stopped. `None` without a helper, because then nothing can be activated anyway.
async fn make_ready(
    service: &Arc<Service>,
    snapshot: &str,
    handle: &Handle,
) -> Result<Option<Ready>> {
    if service.helper(doma_bus::ACTIVATION).await?.is_none() {
        return Ok(None);
    }
    handle.say("Getting ready to activate them", None);
    let snapshot = snapshot.to_owned();
    let snapshot = service.apart(move |service| {
        let store = service.places.snapshots();
        let snapshot = Snapshot::open(&store, &snapshot)?;
        let marker = snapshot
            .folder
            .join(DOMA_SOURCE)
            .join("nix/archives/artifacts.nix");
        let guarded = snapshot.manifest()?.build == Build::Folder
            && marker.try_exists().map_err(Failure::io(&marker))?;
        Ok((snapshot, guarded))
    });
    let (snapshot, guarded) = snapshot.await?;
    let machine = builds::machine(&service.places, &*service.loaded()?);
    let prepared = builds::prepare(service, handle, &snapshot, &machine);
    let prepared = handle.unless_cancelled(prepared).await?;
    // It is on the disk since the trial, and stays there from now on.
    let system = Path::new(&prepared.system);
    let apps = &snapshot.setup.software.apps;
    if guarded {
        let system = system.to_owned();
        let apps = apps.clone();
        service
            .apart(move |service| sets::from_folder(&service.places, &system, &apps))
            .await?;
    } else {
        apps::for_system(service, handle, system, apps, Exactly::These).await?;
    }
    Ok(Some(Ready {
        prepared,
        snapshot: snapshot.id,
    }))
}

/// Writes the tested versions into the profile, and those of the apps from Flathub that have arrived. Returns the files that have changed.
fn write(
    service: &Arc<Service>,
    found: Option<&Found>,
    apps: &[Newer],
    ready: Option<Ready>,
    source: Option<crate::automatic::Window>,
) -> Result<Vec<String>> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    let present = Present::of(service)?;
    let proposal = found.map(|found| found.proposal(present.build(), present.lock.as_deref()));
    let proposal = proposal.transpose()?;
    let apps = flathub::changes(service, &loaded, apps);
    let click = crate::automatic::begin(service, source);
    let profile = service.places.active();
    let files = match &proposal {
        Some(proposal) => proposal.write(&profile, &apps)?,
        None => updates::write_changes(&profile, &apps)?,
    };
    writer.reload();
    if let (Some(click), Ok(loaded)) = (click, writer.loaded()) {
        let apps = apps.into_iter().filter_map(|change| match change {
            Change::Set { key, .. } => Some(key),
            _ => None,
        });
        let keys = ["build".into(), "lock".into()].into_iter().chain(apps);
        click.finish(service, &loaded, keys.collect());
    }
    if proposal.is_some() {
        settle(&service.places);
    }
    drop(writer);
    if let Some(ready) = ready {
        // If something else has changed since, the system that was tried out isn't the one that is wanted now.
        if let Err(failure) = builds::is_ready(service, &ready.snapshot, &ready.prepared) {
            tracing::warn!("The new system has to be built once more: {failure}");
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test(start_paused = true)]
    async fn a_look_waits_until_the_owner_has_settled_in_and_comes_back_every_day() {
        let begun = tokio::time::Instant::now();
        let looks = Cell::new(0);
        let work = || async { looks.set(looks.get() + 1) };
        let days = |days: u32| begun + FIRST + AGAIN * days + Duration::from_secs(1);
        tokio::select! {
            () = now_and_then(Woke(None), work) => unreachable!(),
            () = async {
                tokio::time::sleep_until(begun + FIRST - Duration::from_secs(1)).await;
                assert_eq!(looks.get(), 0);
                tokio::time::sleep_until(days(0)).await;
                assert_eq!(looks.get(), 1);
                tokio::time::sleep_until(days(2)).await;
                assert_eq!(looks.get(), 3);
            } => {}
        }
    }
}

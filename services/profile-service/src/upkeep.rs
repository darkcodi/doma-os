//! What follows a change of the profile without anybody waiting for it: telling the greeter who signs in here, and clearing
//! away what is older than the owner wants to keep.

use crate::builds;
use crate::error::{Failure, Result};
use crate::notes;
use crate::others::nix;
use crate::photo;
use crate::places::{Places, write_whole};
use crate::service::{Loaded, Now, Service};
use crate::sets;
use crate::visits::Origin;
use doma_bus::ActivationProxy;
use doma_bus::types::Generation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Snapshots that nobody has used for this long go away, unless a system on the disk was made from them.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// `greeter.json`: what the greeter and the lock screen show before anybody has signed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Greeter {
    version: u32,
    users: Vec<User>,
    keyboard: String,
    /// How the keys behave: what Caps Lock does counts for a password, too.
    #[serde(default)]
    keys: doma_profile::Keyboard,
    language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct User {
    name: String,
    full_name: Option<String>,
    /// Left out if there is none. A greeter that doesn't know pictures reads over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
    /// Whether there is a photo beside this file, and which. An older greeter reads over it, too, and has the picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    photo: Option<String>,
}

/// Never ends.
pub async fn follow(service: Arc<Service>) {
    let mut days = None;
    loop {
        if let Now::Good(loaded) = service.now() {
            if let Err(failure) = tell_greeter(&service, &loaded).await {
                tracing::warn!("The greeter goes on with the names from before: {failure}");
            }
            let wanted = Some(loaded.setup.storage.versions_days);
            if days != wanted {
                days = wanted;
                if let Err(failure) = tidy(&service).await {
                    tracing::warn!("Old versions are still on the disk: {failure}");
                }
            }
        }
        service.settings_changed.notified().await;
    }
}

// For the greeter.

async fn tell_greeter(service: &Arc<Service>, loaded: &Arc<Loaded>) -> Result<()> {
    let folder = service.places.greeter.clone();
    let account = loaded.setup.account.clone();
    let name = account.as_ref().map(|account| account.name.clone());
    let name = name
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default();
    let mut wanted = Greeter {
        version: 1,
        users: vec![User {
            name,
            picture: account
                .as_ref()
                .and_then(|account| account.picture)
                .map(|picture| picture.name().to_owned()),
            photo: None,
            full_name: account.and_then(|account| account.full_name),
        }],
        keyboard: loaded.setup.system.keyboard.clone(),
        keys: loaded.setup.keyboard,
        language: loaded.setup.system.language.clone(),
    };
    let photo = loaded.photo.clone();
    service
        .apart(move |service| {
            // Without Doma's own NixOS underneath, there is no greeter that would want to know.
            if std::fs::create_dir_all(&folder).is_err() {
                return Ok(());
            }
            let place = folder.join("greeter.json");
            let known = std::fs::read(&place).ok();
            let known = known.and_then(|text| serde_json::from_slice::<Greeter>(&text).ok());
            let before = known.iter().flat_map(|known| &known.users).next();
            let before = before.and_then(|user| user.photo.as_deref());
            let profile = &service.places.active();
            // The pixels first: whoever reads the file meanwhile has the photo from before, or none.
            wanted.users[0].photo = photo::for_greeter(&folder, profile, photo.as_ref(), before);
            if known.as_ref() != Some(&wanted) {
                write_for_all(&place, &serde_json::to_vec_pretty(&wanted)?)?;
            }
            if wanted.users[0].photo.is_none() {
                photo::forget(&folder);
            }
            Ok(())
        })
        .await
}

/// The greeter runs as a user of its own, so it has to be able to read this.
pub(crate) fn write_for_all(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    write_whole(path, bytes)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
        .map_err(Failure::io(path))
}

// Clearing away.

/// Is there as long as sets have gone and Nix hasn't cleared away what was in them. Whatever begins stops that, and the next service
/// has to know as well.
fn left_over(places: &Places) -> PathBuf {
    places.state.join("clear-away")
}

/// Lets go of the sets of apps that nothing needs any more, and has Nix clear away what is in no other.
async fn clear_sets(service: &Arc<Service>, days: u32) -> Result<()> {
    let ways_back = systems_on_the_disk(service).await?;
    let old = service.apart(move |service| old_sets(service, days, &ways_back));
    let old = old.await?;
    let mark = left_over(&service.places);
    if !old.is_empty() {
        // The menu before the start doesn't offer versions with these apps any more. Only then they go.
        notes::forget_sets(service, &old).await?;
        let count = old.len();
        let its = mark.clone();
        let gone = service.apart(move |service| {
            // An empty file, because this is when a disk is full.
            if let Err(error) = File::create(&its) {
                tracing::warn!("{}: {error}", its.display());
            }
            sets::let_go(&service.places, &old)
        });
        match gone.await {
            Ok(()) => tracing::info!("{count} old sets of apps are gone."),
            // Some of them may be.
            Err(failure) => tracing::warn!("Not all old sets of apps are gone: {failure}"),
        }
    } else if !mark.exists() {
        return Ok(());
    }
    let nix = nix::nix(&service.places)?;
    // It takes away whatever nobody holds, and that can be what a job has just fetched. The next time is soon enough.
    if let Some(cleared) = service.jobs.unless_busy(nix.clear_away()).await {
        cleared?;
        // If that fails, the next time only finds nothing to clear away.
        let _ = std::fs::remove_file(&mark);
    }
    Ok(())
}

/// All versions of the system that can still be started. None without a helper, as on a virtual screen.
async fn systems_on_the_disk(service: &Arc<Service>) -> Result<Vec<PathBuf>> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(Vec::new());
    };
    let list = ActivationProxy::new(&bus).await?.generations().await?;
    let list: Vec<Generation> = serde_json::from_str(&list)?;
    Ok(list.into_iter().map(|one| one.system.into()).collect())
}

/// The keys of sets that haven't counted for so many days, and that nothing leads to, and drafts that somebody has left. `ways_back`
/// are systems that need the apps that they had last, however long ago that was.
fn old_sets(service: &Service, days: u32, ways_back: &[PathBuf]) -> Result<Vec<String>> {
    let places = &service.places;
    let mut rooted = sets::rooted(places);
    let mut needed: BTreeSet<PathBuf> = BTreeSet::new();
    let present = sets::present(places).map(|set| set.path);
    needed.extend(present.clone());
    needed.extend(Origin::read(places).and_then(|origin| origin.set));
    needed.extend(notes::sets_that_stay(service)?);
    // The one before the present one, as for systems. No version may have had it.
    let others = rooted
        .iter()
        .filter(|(_, set, _)| Some(set) != present.as_ref());
    let last = others.max_by_key(|(_, _, used)| *used);
    needed.extend(last.map(|(_, set, _)| set.clone()));
    let lines = sets::lines(places);
    let makers: BTreeSet<PathBuf> = ways_back
        .iter()
        .filter_map(|one| sets::maker(one))
        .collect();
    for maker in makers {
        let its = rooted
            .iter()
            .filter(|(key, ..)| lines.get(key).is_some_and(|line| line.maker == maker));
        let last = its.max_by_key(|(_, _, used)| *used);
        needed.extend(last.map(|(_, set, _)| set.clone()));
    }
    let mut keys = BTreeSet::new();
    if let Ok(loaded) = service.loaded() {
        let apps = [
            Some(loaded.setup.software.apps.clone()),
            builds::apps_that_wait(places),
        ];
        let mut systems = builds::still_to_come(service, &loaded)?;
        systems.push(places.system.clone());
        for maker in systems.iter().filter_map(|system| sets::maker(system)) {
            keys.extend(apps.iter().flatten().map(|apps| sets::key(&maker, apps)));
        }
    }
    let now = jiff::Timestamp::now();
    rooted.retain(|(key, set, used)| {
        let age = used.map(|used| now.as_second() - used.as_second());
        let is_old = age.is_none_or(|age| age > i64::from(days) * 24 * 60 * 60);
        is_old && !needed.contains(set) && !keys.contains(key)
    });
    let mut old: Vec<String> = rooted.into_iter().map(|(key, ..)| key).collect();
    old.extend(sets::left_over(places, UNUSED));
    Ok(old)
}

/// Removes versions of the system and sets of apps that are older than the owner wants to keep, and what they were made from.
pub async fn tidy(service: &Arc<Service>) -> Result<()> {
    let days = service.loaded()?.setup.storage.versions_days;
    if let Some(bus) = service.helper(doma_bus::ACTIVATION).await? {
        let helper = ActivationProxy::new(&bus).await?;
        let removed = helper.tidy(days).await?;
        if removed > 0 {
            tracing::info!("{removed} old versions of the system are gone.");
        }
    }
    if let Err(failure) = clear_sets(service, days).await {
        tracing::warn!("Old apps are still on the disk: {failure}");
    }
    crate::flathub::tidy(service).await;
    service
        .apart(|service| {
            let places = &service.places;
            let keep: Vec<String> = builds::systems(places)
                .into_values()
                .filter(|ready| ready.system.exists())
                .map(|ready| ready.snapshot)
                .collect();
            doma_snapshot::collect_garbage(&places.snapshots(), &keep, UNUSED)?;
            // What earlier versions kept to share a setup. An image had several gigabytes.
            for left in ["images", "opened", "shared.git"] {
                let _ = std::fs::remove_dir_all(places.state.join(left));
            }
            // What a visit left behind that was interrupted.
            let visits: PathBuf = places.state.join("visits");
            for left in std::fs::read_dir(&visits).into_iter().flatten().flatten() {
                let old = left.metadata().and_then(|about| about.modified());
                let old = old.ok().and_then(|time| time.elapsed().ok());
                if old.is_some_and(|age| age > UNUSED) {
                    let _ = std::fs::remove_dir_all(left.path());
                }
            }
            Ok(())
        })
        .await
}

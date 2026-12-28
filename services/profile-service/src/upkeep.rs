//! What follows a change of the profile without anybody waiting for it: telling the greeter who signs in here, and clearing
//! away what is older than the owner wants to keep.

use crate::builds;
use crate::error::{Failure, Result};
use crate::photo;
use crate::places::write_whole;
use crate::service::{Loaded, Now, Service};
use doma_bus::ActivationProxy;
use serde::{Deserialize, Serialize};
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
            let profile = &service.places.profile;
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

/// Removes versions of the system that are older than the owner wants to keep, and what they were made from.
pub async fn tidy(service: &Arc<Service>) -> Result<()> {
    let days = service.loaded()?.setup.storage.versions_days;
    if let Some(bus) = service.helper(doma_bus::ACTIVATION).await? {
        let helper = ActivationProxy::new(&bus).await?;
        let removed = helper.tidy(days).await?;
        if removed > 0 {
            tracing::info!("{removed} old versions of the system are gone.");
        }
    }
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

//! Updates: looking for newer versions, trying them out, and taking them into the profile (docs/DESIGN.md, "Updates").
//! What makes an update is the work of `doma-updates`.

use super::nix;
use crate::builds;
use crate::jobs::{Handle, Order};
use crate::places::Places;
use crate::service::{Loaded, News, Now, Service};
use crate::{Failure, Result};
use doma_bus::types::Updates;
use doma_updates::Catalog;
use doma_updates::updates::trial::{self, Bench};
use doma_updates::updates::{self, Error, Found, Inside, Internet, Now as Versions, Watch};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

const LOCK: &str = "flake.lock";

impl From<Error> for Failure {
    fn from(error: Error) -> Failure {
        let code = match &error {
            Error::Offline(_) => "not-reachable",
            Error::Refused(_) => "refused",
            Error::Changed => "changed",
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
}

fn folders(places: &Places) -> updates::Places {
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
    lock: Option<Vec<u8>>,
    apps: Vec<String>,
}

impl Present {
    fn of(service: &Service) -> Result<Present> {
        let loaded = service.loaded()?;
        let lock = match std::fs::read(service.places.profile.join(LOCK)) {
            Ok(lock) => Some(lock),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(Failure::io(LOCK)(error)),
        };
        let apps = crate::own::apps(&loaded)?.into_keys().collect();
        Ok(Present { loaded, lock, apps })
    }

    fn build(&self) -> &str {
        &self.loaded.setup.build
    }
}

/// Makes Software show the versions that the profile has now. Called after its lock file has changed.
pub fn settle(places: &Places) {
    let settle = || -> Result<()> {
        let path = places.profile.join(LOCK);
        let lock = std::fs::read(&path).map_err(Failure::io(&path))?;
        Ok(updates::settle(&lock, &folders(places))?)
    };
    if let Err(failure) = settle() {
        tracing::warn!("The app catalog stays as it was: {failure}");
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
        Ok(found.map_or_else(Updates::default, |found| {
            found.shown(present.build(), present.lock.as_deref())
        }))
    };
    service.apart(known).await
}

/// Looks for security fixes and newer versions, and tries them out. Returns the ID of the job. It ends once what was
/// found has passed its test, or hasn't.
pub async fn look(service: &Arc<Service>) -> Result<String> {
    // Without a profile there is nothing to update, and nobody has to wait to hear that.
    service.loaded()?;
    let order = Order::new("look-for-updates", "Looking for updates").about("updates");
    let service = Arc::clone(service);
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let nix = nix::nix(&service.places)?;
        let program = nix.places.nix.join("nix");
        let watch = handle.clone();
        let (mut found, present) = service
            .apart(move |service| {
                let places = &service.places;
                let present = Present::of(service)?;
                // Without it, only apps are compared.
                let running = updates::inside(&program, &places.system).unwrap_or_else(|error| {
                    tracing::warn!("Nobody knows what the running system is made of: {error}");
                    Inside::default()
                });
                let versions = Versions {
                    build: present.build(),
                    lock: present.lock.as_deref(),
                    apps: &present.apps,
                    running: &running,
                };
                let world = Internet::new("git".into(), program, places.state.clone());
                let at = jiff::Timestamp::now();
                let folders = folders(places);
                let found = updates::look(&versions, at, &folders, &world, &watch)?;
                Ok((found, present))
            })
            .await?;
        if let (None, Some(first)) = (&present.lock, found.first_lock()) {
            // These are the versions that the profile uses anyway.
            write_first(&service, first.to_vec()).await?;
        }
        if found.needs_test() {
            let result = test(&service, &nix, &found, &present, &handle).await;
            trial::note(&mut found, &result, &present.apps);
            found.save(&folders(&service.places))?;
            match result {
                // It is noted down, and the window says it.
                Ok(_) | Err(Error::Refused(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        service.tell(News::Status);
        Ok(json!({"updates": found.list.len(), "trouble": found.trouble()}))
    }))
}

async fn write_first(service: &Arc<Service>, lock: Vec<u8>) -> Result<()> {
    let write = move |service: &Arc<Service>| {
        let writer = service.write()?;
        let path = service.places.profile.join(LOCK);
        // Somebody else may have been faster.
        if writer.loaded().is_ok() && !path.exists() {
            super::use_here::write(&path, &lock)?;
            writer.reload();
        }
        Ok(())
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
    let bench = Bench {
        nix,
        profile: &places.profile,
        machine: &machine,
        state: &places.state,
        ssh_key: key.exists().then_some(key.as_path()),
        running: &places.system,
        catalog: catalog.as_ref(),
    };
    tokio::select! {
        tried = trial::try_out(&bench, found, handle) => tried,
        () = handle.stop.set() => Err(Error::Cancelled),
    }
}

/// Takes the tested versions into the profile, as a change like any other. Returns the ID of the job. Nothing is built.
pub async fn take(service: &Arc<Service>) -> Result<String> {
    service.loaded()?;
    let order = Order::new("update", "Taking the new versions").about("update");
    let service = Arc::clone(service);
    Ok(Arc::clone(&service.jobs).start(order, |_| async move {
        let files = service
            .apart(|service| {
                let writer = service.write()?;
                // Also refuses on a visit, and while the profile has a mistake in it.
                let loaded = writer.loaded()?;
                // Without NixOS underneath, this notes down which versions are running before they change.
                builds::not_active(&service.places, &loaded)?;
                let present = Present::of(service)?;
                let found = Found::load(&folders(&service.places)).ok_or_else(|| {
                    Failure::refused("Doma hasn't looked for updates yet. Look for them first.")
                })?;
                let proposal = found.proposal(present.build(), present.lock.as_deref())?;
                let files = proposal.write(&service.places.profile)?;
                writer.reload();
                settle(&service.places);
                Ok(files)
            })
            .await?;
        // The lock file isn't one of the files that make up the setup, so nobody else would say so.
        service.tell(News::Status);
        Ok::<Value, Failure>(json!({"files": files}))
    }))
}

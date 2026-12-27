//! Another version of the system can bring another build of Doma's desktop. It takes the place of the running one while all
//! windows stay open, also when the owner goes back in History.
//!
//! The session manager does that. This service only knows when it is time, and then makes room for the next one of itself,
//! because the new build may know settings that this one doesn't.

use crate::error::Result;
use crate::service::Service;
use doma_bus::SessionProxy;
use doma_bus::types::{Part, Pending, PendingState};
use doma_profile::{Activation, Difference};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The jobs that switch to another system. Their result has to be out before the window that waits for it starts again.
///
/// `get-changes` does that without a click, if the owner wants it that way.
pub const SWITCHING: &[&str] = &["activate", "visit", "use", "get-changes"];

/// Returns once this service belongs to a build that no longer runs, and has nothing left to do.
pub async fn follow(service: Arc<Service>) {
    loop {
        service.switched.notified().await;
        match renew(&service).await {
            Ok(None) => {}
            Ok(Some(build)) => {
                if service.places.programs != build.join("bin") {
                    // A large download would keep the next one waiting, and it can go on with it just as well.
                    crate::apps::make_room(&service);
                    service.jobs.over(&[]).await;
                    tracing::info!("The next profile service takes over");
                    return;
                }
            }
            // If the new one doesn't start, the session manager has brought the old one back and told the owner.
            Err(failure) => tracing::warn!("The desktop stays the one from before: {failure}"),
        }
    }
}

/// Has the desktop replaced if the running system has another one. Returns the new build.
async fn renew(service: &Arc<Service>) -> Result<Option<PathBuf>> {
    service.jobs.over(SWITCHING).await;
    let system = service.places.system.clone();
    let Some(wanted) = service.apart(move |_| Ok(build_in(&system))).await? else {
        return Ok(None);
    };
    let session = SessionProxy::builder(service.session_bus()?)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    if Path::new(&session.build().await?) == wanted {
        return Ok(None);
    }
    session.replace(&wanted.to_string_lossy()).await?;
    Ok(Some(wanted))
}

/// The session manager and the app proxy hold the whole session. They make room for those of another build, but an older one
/// can't, and one that doesn't understand the other stays. Then the owner has to know that a part of the update is still to
/// come.
///
/// The session manager starts this service after both have made room, and starts another one for the next build. So it is
/// enough to look once.
pub async fn waits_for_sign_in(service: &Arc<Service>) -> Option<Pending> {
    let waits = service.waits_for_sign_in.get_or_init(async || {
        let programs = &service.places.programs;
        let session = program(session_manager(service).await);
        let proxy = program(app_proxy(service).await);
        session.is_some_and(|running| is_another(programs, SESSION_MANAGER, &running))
            || proxy.is_some_and(|running| is_another(programs, APP_PROXY, &running))
    });
    waits.await.then(|| Pending {
        difference: Difference {
            key: "session".into(),
            text: "The rest of the Doma update".into(),
            activation: Activation::Reboot,
            sensitive: false,
            computers: Vec::new(),
        },
        state: PendingState::NeedsSignIn,
        snapshot: None,
        error: None,
        log: None,
    })
}

const SESSION_MANAGER: &str = "doma-session-manager";
const APP_PROXY: &str = "doma-app-proxy";

/// Whether this build has another program of this name than the one that runs. `programs` can have a link to it.
fn is_another(programs: &Path, name: &str, running: &Path) -> bool {
    let own = programs.join(name).canonicalize();
    // On its own, as in a test, the session can belong to any program.
    running.file_name() == Some(name.as_ref()) && own.is_ok_and(|own| own != running)
}

/// What a process runs.
fn program(process: Option<u32>) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/exe", process?)).ok()
}

/// The process that takes new apps in.
async fn app_proxy(service: &Arc<Service>) -> Option<u32> {
    let session = SessionProxy::builder(service.session_bus().ok()?)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let parts: Vec<Part> = serde_json::from_str(&session.parts().await.ok()?).ok()?;
    parts.into_iter().find(|part| part.name == "app-proxy")?.pid
}

/// The process that holds the session.
async fn session_manager(service: &Arc<Service>) -> Option<u32> {
    let bus = zbus::fdo::DBusProxy::new(service.session_bus().ok()?)
        .await
        .ok()?;
    let name = doma_bus::SESSION.bus.try_into().ok()?;
    let known = bus.get_connection_credentials(name).await.ok()?;
    known.process_id()
}

/// The build of Doma in a system, by where the links to its programs lead. `None` if it has none.
fn build_in(system: &Path) -> Option<PathBuf> {
    let program = doma_beside::in_build(&system.join("sw/bin/doma-compositor"))?;
    Some(program.parent()?.parent()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_session_manager_waits_for_a_sign_in() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().canonicalize().unwrap();
        for (build, part) in [("one", "old"), ("two", "old"), ("three", "new")] {
            let (bin, part) = (store.join(build).join("bin"), store.join(part));
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(&part).unwrap();
            std::fs::write(part.join(SESSION_MANAGER), "").unwrap();
            std::os::unix::fs::symlink(part.join(SESSION_MANAGER), bin.join(SESSION_MANAGER))
                .unwrap();
        }
        let running = store.join("old").join(SESSION_MANAGER);
        let another = |bin: &Path, running: &Path| is_another(bin, SESSION_MANAGER, running);
        let waits = |build: &str| another(&store.join(build).join("bin"), &running);
        assert!(!waits("one"));
        // Another build, but with the same session manager in it.
        assert!(!waits("two"));
        assert!(waits("three"));
        assert!(!another(
            &store.join("three/bin"),
            Path::new("/usr/bin/bash")
        ));
        assert!(!another(Path::new("/nowhere"), &running));
    }
}

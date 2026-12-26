//! Another version of the system can bring another build of Doma's desktop. It takes the place of the running one while all
//! windows stay open, also when the owner goes back in History.
//!
//! The session manager does that. This service only knows when it is time, and then makes room for the next one of itself,
//! because the new build may know settings that this one doesn't.

use crate::error::Result;
use crate::service::Service;
use doma_bus::SessionProxy;
use doma_bus::types::{Pending, PendingState};
use doma_profile::{Activation, Difference};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The jobs that switch to another system. Their result has to be out before the window that waits for it starts again.
const SWITCHING: &[&str] = &["activate", "visit", "use"];

/// Returns once this service belongs to a build that no longer runs, and has nothing left to do.
pub async fn follow(service: Arc<Service>) {
    loop {
        service.switched.notified().await;
        match renew(&service).await {
            Ok(None) => {}
            Ok(Some(build)) => {
                if service.places.programs != build.join("bin") {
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

/// The session manager holds the whole session, so it is the one part that no other build can replace while the session runs.
/// If this build has another one, the owner has to know that a part of the update is still to come.
///
/// Each session has one from its beginning to its end, and this service belongs to one build. So it is enough to look once.
pub async fn waits_for_sign_in(service: &Arc<Service>) -> Option<Pending> {
    let waits = service.waits_for_sign_in.get_or_init(async || {
        let running = session_manager(service).await;
        running.is_some_and(|running| is_another(&service.places.programs, &running))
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

/// Whether this build has another session manager than the one that runs. `programs` can have a link to it.
fn is_another(programs: &Path, running: &Path) -> bool {
    let own = programs.join(SESSION_MANAGER).canonicalize();
    // On its own, as in a test, the session can belong to any program.
    running.file_name() == Some(SESSION_MANAGER.as_ref()) && own.is_ok_and(|own| own != running)
}

/// The program that holds the session.
async fn session_manager(service: &Arc<Service>) -> Option<PathBuf> {
    let bus = zbus::fdo::DBusProxy::new(service.session_bus().ok()?)
        .await
        .ok()?;
    let name = doma_bus::SESSION.bus.try_into().ok()?;
    let known = bus.get_connection_credentials(name).await.ok()?;
    std::fs::read_link(format!("/proc/{}/exe", known.process_id()?)).ok()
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
        let waits = |build: &str| is_another(&store.join(build).join("bin"), &running);
        assert!(!waits("one"));
        // Another build, but with the same session manager in it.
        assert!(!waits("two"));
        assert!(waits("three"));
        assert!(!is_another(
            &store.join("three/bin"),
            Path::new("/usr/bin/python3")
        ));
        assert!(!is_another(Path::new("/nowhere"), &running));
    }
}

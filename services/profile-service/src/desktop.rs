//! Another version of the system can bring another build of Doma's desktop. It takes the place of the running one while all
//! windows stay open, also when the owner goes back in History.
//!
//! The session manager does that. This service only knows when it is time, and then makes room for the next one of itself,
//! because the new build may know settings that this one doesn't.

use crate::error::Result;
use crate::service::Service;
use doma_bus::SessionProxy;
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
                let own = std::env::current_exe().and_then(|program| program.canonicalize());
                if own.is_ok_and(|own| !own.starts_with(&build)) {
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

/// The build of Doma in a system, by where its programs really are. `None` if it has none.
fn build_in(system: &Path) -> Option<PathBuf> {
    let program = system.join("sw/bin/doma-compositor").canonicalize().ok()?;
    Some(program.parent()?.parent()?.to_owned())
}

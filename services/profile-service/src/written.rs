//! Files that Doma has just put into the home folder because the owner wanted it: from the repository, or an earlier version of one.
//! Some of them start something, such as `~/.bashrc`. The next start of the computer would put them away as strangers
//! (`services/starts`), so that service hears about each.

use crate::error::Result;
use crate::service::Service;
use doma_bus::{STARTS, StartsProxy};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

static NEW: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static BELL: Notify = Notify::const_new();

/// `path` starts with `~/`. What starts something is in a hidden folder or file, so nothing else matters.
pub fn note(path: &str) {
    if path.starts_with("~/.") {
        let mut new = NEW.lock().unwrap_or_else(PoisonError::into_inner);
        new.insert(path.into());
        BELL.notify_one();
    }
}

pub async fn follow(service: Arc<Service>) {
    loop {
        BELL.notified().await;
        let new = std::mem::take(&mut *NEW.lock().unwrap_or_else(PoisonError::into_inner));
        if new.is_empty() {
            continue;
        }
        if let Err(failure) = declare(&service, new).await {
            tracing::warn!(
                "Files from the repository may be put away at the next start: {failure}"
            );
        }
    }
}

async fn declare(service: &Service, new: BTreeSet<String>) -> Result<()> {
    // Without the service, nobody puts anything away.
    let Some(bus) = service.helper(STARTS).await? else {
        return Ok(());
    };
    let starts = StartsProxy::new(&bus).await?;
    Ok(starts.declare(new.into_iter().collect()).await?)
}

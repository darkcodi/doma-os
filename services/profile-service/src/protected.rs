//! Which files only some programs may open, between the guard and the profile. `docs/PROTECTED_FILES.md` says which copy counts, and
//! `crates/history/src/protected.rs` what the file looks like.
//!
//! The guard has the list that counts. This service brings it into the profile, and says what the profile wants to be different. **The guard
//! asks the owner before that opens anything**, and nothing here waits for it: it says `files_changed` once somebody has answered.
//!
//! This service may also open everything that is protected, because it brings encrypted files into the home folder. So it says that it is
//! here, and again to a guard that was replaced.

use crate::answers::{place_of, text, write};
use crate::automatic::{self, Window};
use crate::error::{Failure, Result};
use crate::service::{News, Now, Service};
use doma_guard::files::{Files, InProfile, Rules};
use doma_history::{PROTECTED, PROTECTED_KEY, read_protected, write_protected};
use futures_util::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

/// Says that there is something to look at.
#[derive(Default)]
pub struct Turn {
    changed: Notify,
    /// Doma has changed the profile for the owner. Only then does a file that is gone say that nothing is different.
    clicked: AtomicBool,
}

impl Turn {
    /// The profile may be another one.
    pub fn look(&self) {
        self.changed.notify_one();
    }

    /// After **Undo** or **Get changes**.
    pub fn after_a_click(&self) {
        self.clicked.store(true, Ordering::Relaxed);
        self.changed.notify_one();
    }
}

/// The file in the profile and what is in it. No text if it isn't there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Copy {
    path: PathBuf,
    text: String,
}

/// `None`: there is no profile that counts, or no place in it. While somebody visits an older version, everything stays as it is.
fn copy(service: &Service) -> Result<Option<Copy>> {
    if service.visiting()?.is_some() {
        return Ok(None);
    }
    let Now::Good(loaded) = service.now() else {
        return Ok(None);
    };
    let Some(path) = place_of(service, &loaded, PROTECTED) else {
        return Ok(None);
    };
    // A link or a folder with this name says nothing, and Doma doesn't write there.
    Ok(text(&path)?.map(|text| Copy { path, text }))
}

/// Writes what counts, if the file is still as it was. Returns what it says now.
fn bring(service: &Arc<Service>, before: &Copy, rules: &Rules) -> Result<Option<Copy>> {
    let writer = service.write()?;
    let Now::Good(loaded) = service.now() else {
        return Ok(None);
    };
    if copy(service)?.as_ref() != Some(before) {
        // Somebody was faster, and the next look is about that.
        service.protected.look();
        return Ok(None);
    }
    let text = write_protected(rules);
    let bus = service.session_bus().ok().and_then(|bus| bus.unique_name());
    let window = Window {
        sender: bus.map(|name| name.to_string()).unwrap_or_default(),
        page: PROTECTED_KEY.into(),
    };
    let click = automatic::begin(service, Some(window));
    match text.is_empty() {
        true => std::fs::remove_file(&before.path).map_err(Failure::io(&before.path))?,
        false => write(&before.path, text.as_bytes(), 0o644)?,
    }
    if let Some(click) = click {
        click.finish(service, &loaded, vec![PROTECTED_KEY.into()]);
    }
    drop(writer);
    service.tell(News::Status);
    Ok(Some(Copy {
        path: before.path.clone(),
        text,
    }))
}

/// The file is there and says nothing. Somebody may be about to write it, as an editor that empties it first.
fn is_blank(copy: &Copy) -> bool {
    copy.text.trim().is_empty() && copy.path.exists()
}

/// Makes both say the same. `last` is the file as this service has left it: whoever has changed it since has done that while the service ran.
/// `is_quiet`: nobody has written in the profile for a moment. The watcher sees to that, and calls again if somebody is writing now.
async fn settle(
    service: &Arc<Service>,
    files: &Files,
    last: &mut Option<Copy>,
    is_quiet: bool,
) -> Result<()> {
    let Some(now) = service.apart(|service| copy(service)).await? else {
        *last = None;
        return Ok(());
    };
    if !is_quiet && (is_blank(&now) || last.as_ref().is_some_and(|last| *last != now)) {
        return Ok(());
    }
    let clicked = service.protected.clicked.swap(false, Ordering::Relaxed);
    let before = last.take();
    let said = match now.text.trim().is_empty() {
        true => clicked.then(Rules::default),
        false => read_protected(&now.text),
    };
    let was_seen = before.is_some_and(|before| before.path == now.path && before != now);
    let settled = files
        .settle(&InProfile {
            rules: said.clone(),
            was_seen,
        })
        .await?;
    if settled.waits {
        *last = Some(now);
        return Ok(());
    }
    let says_so = said.as_ref() == Some(&settled.rules);
    if says_so || (now.text.is_empty() && settled.rules == Rules::default()) {
        *last = Some(now);
        return Ok(());
    }
    let (rules, before) = (settled.rules.clone(), now);
    let brought = service.apart(move |service| bring(service, &before, &rules));
    let Some(brought) = brought.await? else {
        return Ok(());
    };
    // Now the guard knows that the profile has it, and doesn't take the same for a wish later.
    let rules = Some(settled.rules);
    let was_seen = false;
    files.settle(&InProfile { rules, was_seen }).await?;
    *last = Some(brought);
    Ok(())
}

/// Says once that this service is here, and waits until the guard has heard it, but not for long.
pub async fn say_here(service: &Service) {
    let Some(bus) = service.system_bus().await else {
        return;
    };
    let said = async { Files::on(bus).await?.here().await };
    if let Err(error) = said.await {
        tracing::info!("The guard doesn't know the profile service yet: {error}");
    }
}

/// Keeps both at the same list for as long as the service runs.
pub async fn follow(service: Arc<Service>) {
    let Some(bus) = service.system_bus().await else {
        return;
    };
    let connect = async {
        let files = Files::on(bus).await?;
        let changed = files.proxy().receive_files_changed().await?;
        let owner = files.proxy().inner().receive_owner_changed().await?;
        Ok::<_, doma_bus::Error>((files, changed, owner))
    };
    let (files, mut changed, mut owner) = match connect.await {
        Ok(all) => all,
        Err(error) => {
            return tracing::warn!(
                "Which files are protected doesn't get into the profile: {error}"
            );
        }
    };
    let mut last = None;
    let mut is_new = true;
    let mut is_quiet = true;
    loop {
        if std::mem::take(&mut is_new) {
            match files.here().await {
                Ok(()) => service.firefox.is_another(),
                // Without a guard, nothing is different: the kernel knows what it was told.
                Err(error) => {
                    tracing::info!("The guard doesn't know the profile service: {error}");
                }
            }
        }
        if let Err(failure) = settle(&service, &files, &mut last, is_quiet).await {
            tracing::info!("Which files are protected isn't in the profile yet: {failure}");
        }
        tokio::select! {
            () = service.protected.changed.notified() => is_quiet = true,
            Some(_) = changed.next() => is_quiet = false,
            Some(new) = owner.next() => (is_new, is_quiet) = (new.is_some(), false),
            else => return,
        }
    }
}

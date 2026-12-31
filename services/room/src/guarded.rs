//! Protected files: the guard hears which app starts, before the first file of it is touched (docs/PROTECTED_FILES.md, "Apps in rooms").
//!
//! The guard knows an app in a room only from here, so everything that goes into the room is said first: also a program that comes later. If
//! it may open something protected, its room is made with the tools of the system alone.

use anyhow::{Result, bail};
use doma_guard::files::{Files, InRoom, RoomSaid};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A guard that is being replaced is back sooner.
const PATIENCE: Duration = Duration::from_secs(5);
const AGAIN: Duration = Duration::from_millis(50);

/// Something protected can be opened in this room. So nothing that was named in the environment may help to make it.
static CAREFUL: AtomicBool = AtomicBool::new(false);

pub fn is_careful() -> bool {
    CAREFUL.load(Ordering::Relaxed)
}

/// Says what is about to start. An error is what the owner should read, and then it doesn't start.
///
/// `home` is the app's own home folder. If the guard doesn't answer, that says whether anything is protected at all.
pub async fn says(room: &InRoom, home: &Path) -> Result<()> {
    let asked = tokio::time::timeout(PATIENCE, async {
        loop {
            match ask(room).await {
                Ok(said) => return Some(said),
                // Nothing is protected, or there is no guard at all, as on a virtual screen. Nobody waits for one then.
                Err(why) if !is_refused(home) => {
                    tracing::debug!("the guard of protected files doesn't answer: {why}");
                    return None;
                }
                Err(_) => tokio::time::sleep(AGAIN).await,
            }
        }
    });
    match asked.await {
        Ok(Some(said)) if !said.no.is_empty() => bail!("{}", said.no),
        Ok(Some(said)) => {
            if said.is_careful {
                CAREFUL.store(true, Ordering::Relaxed);
            }
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(_) if !is_refused(home) => Ok(()),
        Err(_) => bail!("Doma's protection isn't answering. Try again in a moment."),
    }
}

async fn ask(room: &InRoom) -> Result<RoomSaid, doma_bus::Error> {
    // Without the bus of the system, there is nobody to ask.
    Files::system().await?.room(room).await
}

/// Whether the kernel keeps everybody out of this folder. One that isn't there yet isn't protected either.
fn is_refused(home: &Path) -> bool {
    let place = home.join(format!(".doma-{}", std::process::id()));
    match std::fs::File::create_new(&place) {
        Ok(_) => {
            let _ = std::fs::remove_file(place);
            false
        }
        Err(error) => error.kind() == io::ErrorKind::PermissionDenied,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_takes_no_files() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        assert!(!is_refused(folder.path()) && !is_refused(&folder.path().join("none")));
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        let set = |mode| {
            std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(mode)).unwrap()
        };
        set(0o500);
        // Root may do everything.
        assert!(is_refused(folder.path()) || rustix::process::geteuid().is_root());
        set(0o700);
    }
}

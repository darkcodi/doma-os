//! `doma-lookout keys`: the look for keys that every program can read. `crates/loose-keys` looks and keeps the list, the window
//! `apps/loose-keys` shows it, and here is only when to look and what the balloon says.

use crate::balloon::{Balloon, Button};
use crate::memory::Memory;
use crate::{due, state_folder};
use doma_bus::ProfileProxy;
use doma_loose_keys::look::Where;
use doma_loose_keys::outside::{Guard, Nobody};
use doma_loose_keys::{Key, Limits, List, look, words};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const LOOK: &str = "keys";
/// What a click leads to.
const WINDOW: &str = "doma:loose-keys/show";
/// Whoever shows balloons or knows the profile answers within this time.
const SOON: Duration = Duration::from_secs(10);
/// A new computer, or one with a new Doma, has enough to say at first. So the first look waits this long, in seconds.
const PEACE: i64 = 2 * 24 * 60 * 60;

pub fn run(now: bool) -> Result<(), String> {
    // It reads all of the owner's files, so it has no way to the internet and starts nothing.
    doma_limits::give_up("loose-keys");
    let home = std::env::home_dir().ok_or("There is no home folder.")?;
    let state = state_folder(|name| std::env::var_os(name)).ok_or("There is no home folder.")?;
    // Two looks at once would only slow each other down.
    let mut memory = Memory::open(&state, LOOK)
        .map_err(|e| format!("the day of the last look can't be read: {e}"))?;
    if !now && !(due::is_due(&memory) && is_time(&state, Timestamp::now())?) {
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let bus = within(&runtime, zbus::Connection::session());
    let bus = bus.ok_or("the session bus doesn't answer")?;
    let bus = bus.map_err(|e| format!("the session bus can't be reached: {e}"))?;
    if !now && !runtime.block_on(is_on(&bus)) {
        return Ok(());
    }
    daily(&home, &state, &Nobody.guarded(), |balloon| {
        within(&runtime, balloon.show(&bus)).ok_or("nobody answers")?
    })?;
    memory.looked();
    memory
        .save()
        .map_err(|e| format!("the day of this look can't be kept: {e}"))
}

/// What comes out of this work, or nothing if it takes too long. The clock belongs to the runtime, so it is only started in there.
fn within<T>(runtime: &tokio::runtime::Runtime, work: impl Future<Output = T>) -> Option<T> {
    runtime.block_on(async { tokio::time::timeout(SOON, work).await.ok() })
}

/// The balloon opens the window by itself, so no address leads back here.
pub fn open(what: &str) -> Result<(), String> {
    Err(format!("nothing is at {what}"))
}

/// Whether the profile has it switched on. If nobody can say, it waits for another day: it reads all files, and the owner may not
/// want that.
async fn is_on(bus: &zbus::Connection) -> bool {
    let setup = async { ProfileProxy::new(bus).await?.setup().await };
    match tokio::time::timeout(SOON, setup).await {
        Ok(Ok(setup)) => is_on_in(&setup),
        _ => false,
    }
}

fn is_on_in(setup: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(setup) {
        // The profile leaves out what is as it comes.
        Ok(setup) => setup["security"]["keys-in-files"].as_bool().unwrap_or(true),
        Err(_) => false,
    }
}

/// Whether the first days are over. The first call begins them.
fn is_time(state: &Path, now: Timestamp) -> Result<bool, String> {
    let list = List::read(state);
    let waited = list.first.map(|first| now.as_second() - first.as_second());
    match waited {
        // The owner has opened the window already.
        _ if list.looked.is_some() => Ok(true),
        Some(waited) if waited >= 0 => Ok(waited >= PEACE),
        // The first time, or the clock was wrong.
        _ => {
            let begun = List::change(state, |list| list.first = Some(now));
            begun
                .map(|()| false)
                .map_err(|e| format!("the list of keys can't be changed: {e}"))
        }
    }
}

/// Looks, and says what is new. What nobody has shown is said the next time.
pub fn daily(
    home: &Path,
    state: &Path,
    guarded: &[PathBuf],
    show: impl FnOnce(&Balloon) -> Result<(), String>,
) -> Result<(), String> {
    let is_first = List::read(state).looked.is_none();
    let failed = |e| format!("the list of keys can't be changed: {e}");
    let list = look(
        &Where {
            home,
            state,
            guarded,
        },
        &Limits::default(),
        &AtomicBool::new(false),
    )
    .map_err(failed)?;
    let new: Vec<Key> = list.new_ones().cloned().collect();
    if list.is_cut_off {
        tracing::info!("the look for keys came to a limit and goes on the next time");
    }
    if new.is_empty() {
        return Ok(());
    }
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    show(&balloon(&new, is_first, &now)).map_err(|why| format!("nobody shows a balloon: {why}"))?;
    List::change(state, |list| list.tell(&new)).map_err(failed)
}

fn balloon(keys: &[Key], is_first: bool, now: &ZonedDateTime) -> Balloon {
    let (title, text) = words::balloon(keys, is_first, now);
    let button = Button {
        text: "Show".into(),
        address: WINDOW.into(),
    };
    Balloon {
        picture: "key-file",
        title,
        text,
        address: WINDOW.into(),
        buttons: vec![button],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_loose_keys::fake;

    fn file(path: &str) -> String {
        fake::files()
            .into_iter()
            .find(|file| file.0 == path)
            .unwrap()
            .1
    }

    #[test]
    fn a_balloon_comes_once_and_then_only_for_new_keys() {
        let home = tempfile::tempdir().unwrap();
        let (home, state) = (home.path(), home.path().join(".local/state/doma"));
        let look = || {
            let mut shown = None;
            daily(home, &state, &[], |balloon| {
                shown = Some(balloon.clone());
                Ok(())
            })
            .unwrap();
            shown
        };
        for path in [".cargo/credentials.toml", "Projects/shop/.env"] {
            fake::put(home, path, &file(path)).unwrap();
        }
        // Nobody was there to show it.
        assert!(daily(home, &state, &[], |_| Err("nobody".into())).is_err());
        let balloon = look().unwrap();
        assert_eq!(balloon.title, "2 new keys lie in your files");
        assert_eq!(
            (&*balloon.buttons[0].text, &*balloon.buttons[0].address),
            ("Show", "doma:loose-keys/show")
        );
        assert_eq!(look(), None);
        fake::put(home, "Backup/id_rsa", &file("Backup/id_rsa")).unwrap();
        let balloon = look().unwrap();
        assert_eq!(balloon.title, "A new key lies in your files");
        assert_eq!(
            balloon.text,
            "SSH key in ~/Backup/id_rsa. Every program can read it."
        );
        assert_eq!(look(), None);
        // What a balloon can show has no key in it.
        let text = file(".cargo/credentials.toml");
        assert!(!format!("{balloon:?}").contains(text.split('"').nth(1).unwrap()));
    }

    #[test]
    fn the_first_look_waits_two_days() {
        let state = tempfile::tempdir().unwrap();
        let at = |hours: i64| {
            is_time(
                state.path(),
                Timestamp::from_second(1_800_000_000 + hours * 3600).unwrap(),
            )
            .unwrap()
        };
        assert!(!at(0) && !at(1) && !at(47));
        assert!(at(48) && at(400));
        // The clock was in the future, so it begins again.
        assert!(!at(-100) && !at(-90) && at(-52));
        List::change(state.path(), |list| {
            list.first = None;
            list.looked = Some(Timestamp::now());
        })
        .unwrap();
        assert!(at(0), "the owner has looked by themselves");
    }

    #[test]
    fn the_profile_can_switch_it_off() {
        assert!(is_on_in("{}") && is_on_in("{\"security\": {\"known-holes\": false}}"));
        assert!(!is_on_in("{\"security\": {\"keys-in-files\": false}}") && !is_on_in("nothing"));
    }
}

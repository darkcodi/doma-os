//! Who goes first among the apps when there isn't enough for all: what somebody sees goes before what is hidden, and the app in
//! front before all others. See "Who goes first" in `docs/ARCHITECTURE.md`.
//!
//! The compositor says what is seen, and systemd gives the groups of the apps their weights. Between two changes, nothing happens
//! here. The weights are written down nowhere: each is a number that nobody else would choose, so a watcher that comes after one
//! that was cut off finds them, and whatever has another one was set by somebody and stays.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use doma_desktop::{Client, ClientEvent, Seen, Sight, ToCompositor, ToProgram, Topic};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use crate::groups::{self, USUAL};

/// The app that somebody works in.
pub const FRONT: u64 = 1001;
/// Others that can be seen. Not much less, or a video would stutter as soon as the app in front has much to do. The numbers are in
/// `docs/PERFORMANCE.md`.
pub const PART: u64 = 801;
/// What runs in the tab of Terminal that can be seen. It may well be a build, and then a video beside it needs more.
pub const TAB: u64 = 301;

/// Whether this weight comes from here.
pub fn is_ours(weight: u64) -> bool {
    [FRONT, PART, TAB].contains(&weight)
}

/// Changes that come within this time are one, as when somebody goes through windows with `Alt+Tab`.
const TOGETHER: Duration = Duration::from_millis(150);
/// A new tab has no group for a moment. It gets another look after this time, once.
const LATER: Duration = Duration::from_secs(1);
/// So often it looks for a compositor, if there is none. Usually another one is about to start.
const TRIES: u32 = 10;

#[derive(Default)]
pub struct First {
    line: Option<Line>,
    seen: Vec<Seen>,
    /// When to put everybody in order.
    pub due: Option<Instant>,
    /// Since the last news, it has waited for the group of a tab.
    has_waited: bool,
    tries: u32,
    /// Weights that aren't the usual one, by the name of the group.
    given: HashMap<String, u64>,
    /// Those of a watcher before this one have been looked for.
    has_looked: bool,
}

struct Line {
    client: Client,
    readable: AsyncFd<OwnedFd>,
}

/// One group that needs another weight.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub unit: String,
    pub folder: PathBuf,
    pub weight: u64,
}

impl First {
    /// Asks the compositor what somebody sees.
    pub fn connect(&mut self) {
        self.line = open().unwrap_or_else(|e| {
            tracing::debug!("nobody says which windows are seen: {e}");
            None
        });
        if self.line.is_some() {
            self.tries = 0;
            return;
        }
        self.tries += 1;
        if self.tries < TRIES {
            self.due = Some(Instant::now() + LATER);
        } else {
            // Then nobody goes first.
            self.seen.clear();
        }
    }

    /// Whether it is time for [`First::changes`].
    pub fn is_due(&mut self) -> bool {
        if self.due.is_none_or(|due| due > Instant::now()) {
            return false;
        }
        self.due = None;
        if self.line.is_none() {
            // If there is a new compositor, it says what is seen. Until then everybody keeps what they have.
            self.connect();
            return self.tries == TRIES;
        }
        true
    }

    pub async fn readable(&self) {
        match &self.line {
            Some(line) => {
                if let Ok(mut ready) = line.readable.readable().await {
                    ready.clear_ready();
                }
            }
            None => std::future::pending().await,
        }
    }

    pub fn hear(&mut self) {
        let Some(line) = &mut self.line else { return };
        for event in line.client.dispatch() {
            match event {
                ClientEvent::Line(ToProgram::Seen { list }) => {
                    self.seen = list;
                    self.has_waited = false;
                    self.due.get_or_insert_with(|| Instant::now() + TOGETHER);
                }
                ClientEvent::Line(line_of_others) => {
                    if let Some(request) = line_of_others.request() {
                        let refusal = doma_desktop::Refusal::new(
                            doma_desktop::code::UNSUPPORTED,
                            "The watcher has no window.",
                        );
                        line.client.answer(request, Err::<(), _>(refusal));
                    }
                }
                ClientEvent::Gone => {
                    // The next one is about to start, and until then everybody keeps what they have.
                    self.line = None;
                    self.due = Some(Instant::now() + TOGETHER);
                    break;
                }
            }
        }
    }

    /// The weight that a group should have, once it isn't low for being stuck.
    pub fn weight(&self, unit: &str) -> Option<u64> {
        self.given.get(unit).copied()
    }

    /// What has to be different now. `is_low`: whether everything else goes before this group already, because it is stuck.
    pub fn changes(
        &mut self,
        proc: &Path,
        place: &Path,
        is_low: impl Fn(&str) -> bool,
    ) -> Vec<Change> {
        let mut wanted: HashMap<String, (PathBuf, u64)> = HashMap::new();
        let mut want = |way: Vec<(String, PathBuf)>, weight: u64| {
            for (unit, folder) in way {
                let known = wanted.entry(unit).or_insert((folder, USUAL));
                known.1 = known.1.max(weight);
            }
        };
        let mut waits = false;
        for seen in &self.seen {
            let mut way = seen
                .pid
                .map_or_else(Vec::new, |pid| groups::way_to(proc, place, pid));
            if way.is_empty() {
                way = by_name(place, &seen.app);
            }
            let weight = match seen.sight {
                Sight::Front => FRONT,
                Sight::Part => PART,
                Sight::Hidden => {
                    let unit = way.last();
                    match unit.is_some_and(|(_, folder)| groups::plays_sound(proc, folder)) {
                        true => PART,
                        false => USUAL,
                    }
                }
            };
            want(way, weight);
            if let Some(shell) = seen.runs {
                let way = groups::way_to(proc, place, shell);
                let is_tab = way
                    .last()
                    .is_some_and(|(unit, _)| unit.starts_with("doma-tab-"));
                waits |= !is_tab;
                if is_tab && seen.sight != Sight::Hidden {
                    want(way, TAB);
                }
            }
        }
        if waits && !std::mem::replace(&mut self.has_waited, true) {
            self.due = Some(Instant::now() + LATER);
        }
        // Who had more until now, and those of whom nobody has told this watcher.
        let looks = !std::mem::replace(&mut self.has_looked, true);
        for (unit, folder) in groups::all(place) {
            let is_left = looks && groups::weight(&folder).is_some_and(is_ours);
            if is_left || self.given.contains_key(&unit) {
                wanted.entry(unit).or_insert((folder, USUAL));
            }
        }
        self.given.clear();
        let mut changes = Vec::new();
        for (unit, (folder, weight)) in wanted {
            let now = groups::weight(&folder);
            if is_low(&unit) {
                // It gets this as soon as it isn't stuck any more.
                self.given.insert(unit, weight);
                continue;
            }
            // Somebody has given it another one, and knows why.
            if !now.is_some_and(|now| now == USUAL || is_ours(now)) {
                continue;
            }
            if weight != USUAL {
                self.given.insert(unit.clone(), weight);
            }
            if now != Some(weight) {
                changes.push(Change {
                    unit,
                    folder,
                    weight,
                });
            }
        }
        // Whoever gets more comes first.
        changes.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.unit.cmp(&b.unit)));
        changes
    }

    /// Nobody goes before anybody else any more. What [`First::changes`] says then takes everything back.
    pub fn end(&mut self) {
        self.line = None;
        self.seen.clear();
    }
}

fn open() -> io::Result<Option<Line>> {
    let made = Client::connect("watcher", env!("CARGO_PKG_VERSION")).map_err(io::Error::other)?;
    let Some(mut client) = made else {
        return Ok(None);
    };
    client.send(&ToCompositor::Watch {
        what: vec![Topic::Seen],
    });
    let readable = client.as_fd().try_clone_to_owned()?;
    let readable = crate::timers::watch(readable, Interest::READABLE)?;
    Ok(Some(Line { client, readable }))
}

/// Older apps are behind one program that shows the windows of all of them. Their names have to do: `steam_app_570` belongs to
/// `steam`.
fn by_name(place: &Path, app: &str) -> Vec<(String, PathBuf)> {
    let app = app.to_lowercase();
    let is_it = |unit: &str| {
        let name = groups::app_of(unit).to_lowercase();
        let rest = app.strip_prefix(&name).filter(|_| !name.is_empty());
        rest.is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    };
    let mut all = groups::all(place);
    all.retain(|(unit, _)| unit.starts_with("app-") && !unit.ends_with(".slice") && is_it(unit));
    // The one that fits best, and the same one every time.
    all.sort_by_key(|(unit, _)| (usize::MAX - groups::app_of(unit).len(), unit.clone()));
    all.truncate(1);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_app_is_found_by_its_name() {
        let folder = tempfile::tempdir().unwrap();
        for group in [
            "app-doma-steam-41.scope",
            "app-doma-steamer-42.scope",
            "app-flatpak-org.gimp.GIMP-99.scope",
            "doma-tab-7.scope",
        ] {
            std::fs::create_dir(folder.path().join(group)).unwrap();
        }
        let find = |app: &str| by_name(folder.path(), app).pop().map(|(unit, _)| unit);
        let steam = Some("app-doma-steam-41.scope".to_owned());
        assert_eq!(find("steam"), steam);
        assert_eq!(find("steam_app_570"), steam);
        assert_eq!(
            find("Org.Gimp.gimp").as_deref(),
            Some("app-flatpak-org.gimp.GIMP-99.scope")
        );
        assert_eq!(find("tab"), None);
        assert_eq!(find(""), None);
    }
}

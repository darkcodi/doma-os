//! The battery of a virtual screen, in a file that all of its programs follow.

use super::{Battery, Charge, FakePower, Level, PowerState, Turn};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What a test says about the laptop. Whatever is missing is as in [`FakePower::laptop`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
struct Pretended {
    #[serde(skip_serializing_if = "Option::is_none")]
    percent: Option<u8>,
    /// 0: nobody knows how long.
    #[serde(skip_serializing_if = "Option::is_none")]
    minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugged_in: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charge: Option<Charge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    batteries: Option<Vec<One>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stops_charging: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct One {
    percent: u8,
    turn: Turn,
}

impl Pretended {
    fn on(self, mut laptop: PowerState) -> PowerState {
        laptop.plugged_in = self.plugged_in.unwrap_or(laptop.plugged_in);
        if let Some(limit) = &mut laptop.charge_limit {
            limit.on = self.stops_charging.unwrap_or(limit.on);
        }
        if let Some(battery) = &mut laptop.battery {
            let percent = self.percent.unwrap_or(battery.percent);
            let charge = self.charge.unwrap_or(match laptop.plugged_in {
                true => Charge::Charging,
                false => Charge::Discharging,
            });
            let lasts = matches!(charge, Charge::Charging | Charge::Discharging);
            let minutes = self.minutes.or(battery.minutes);
            *battery = Battery {
                percent,
                charge,
                minutes: minutes.filter(|minutes| lasts && *minutes > 0),
                level: match (charge, percent) {
                    // As `nix/modules/power.nix` tells UPower.
                    (Charge::Discharging, 0..=2) => Level::Empty,
                    (Charge::Discharging, 3..=5) => Level::Critical,
                    (Charge::Discharging, 6..=10) => Level::Low,
                    _ => Level::Fine,
                },
            };
        }
        if let Some(batteries) = self.batteries {
            laptop.batteries.truncate(batteries.len());
            for (battery, One { percent, turn }) in laptop.batteries.iter_mut().zip(batteries) {
                (battery.percent, battery.turn) = (percent, turn);
            }
        }
        laptop
    }
}

fn read(file: &Path) -> Option<Pretended> {
    let text = std::fs::read_to_string(file).ok()?;
    if text.trim().is_empty() {
        return Some(Pretended::default());
    }
    let read = serde_json::from_str(&text);
    let odd = |e: &serde_json::Error| tracing::warn!("{} can't be read: {e}", file.display());
    Some(read.inspect_err(odd).unwrap_or_default())
}

fn state(file: &Path) -> PowerState {
    match read(file) {
        Some(pretended) => pretended.on(FakePower::laptop().stage.state.borrow().clone()),
        None => super::desktop(),
    }
}

/// All programs of the screen hear about it, this one as well.
pub(super) fn limit_charging(file: &Path, on: bool) -> std::io::Result<()> {
    let mut pretended = read(file).unwrap_or_default();
    pretended.stops_charging = Some(on);
    let new = file.with_extension("new");
    std::fs::write(&new, serde_json::to_string(&pretended)?)?;
    std::fs::rename(new, file)
}

impl FakePower {
    /// A computer that all programs of a virtual screen see alike. Without the file, it has no battery. An empty one is the
    /// [`laptop`](FakePower::laptop), and what is in it counts instead of that. Every key can be left out:
    ///
    /// ```json
    /// {
    ///   "percent": 7, "minutes": 20, "plugged-in": false, "charge": "discharging",
    ///   "batteries": [{ "percent": 0, "turn": "empty" }, { "percent": 13, "turn": "in-use" }],
    ///   "stops-charging": true
    /// }
    /// ```
    pub fn following(file: impl Into<PathBuf>) -> std::io::Result<FakePower> {
        let file = file.into();
        let folder = file.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let watched = inotify::init(CreateFlags::CLOEXEC)?;
        let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
        inotify::add_watch(&watched, folder, flags | WatchFlags::ONLYDIR)?;
        let power = FakePower {
            file: Some(file.clone()),
            ..FakePower::new()
        };
        power.set(state(&file));
        let follower = Arc::downgrade(&power.stage);
        std::thread::Builder::new()
            .name("fake-power".into())
            .spawn(move || {
                let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
                let mut reader = inotify::Reader::new(&watched, &mut buffer);
                while let Ok(event) = reader.next() {
                    let Some(stage) = follower.upgrade() else {
                        return;
                    };
                    let name = event.file_name().map(|name| name.to_bytes());
                    if name == file.file_name().map(|name| name.as_encoded_bytes()) {
                        let now = state(&file);
                        stage.change(|state| *state = now);
                    }
                }
            })?;
        Ok(power)
    }

    /// The computer of a virtual screen: it [follows](FakePower::following) the file `laptop` in Doma's folder for state, which is
    /// `~/.local/state/doma` there. A fixture can bring it along, and a test can change it.
    pub fn pretend() -> FakePower {
        let follows = folder().map(|folder| FakePower::following(folder.join("laptop")));
        follows.and_then(Result::ok).unwrap_or_default()
    }
}

/// Doma's folder for state, where a virtual screen says what computer it pretends to be.
pub(super) fn folder() -> Option<PathBuf> {
    let set = |name: &str| {
        let folder = std::env::var_os(name).filter(|folder| !folder.is_empty());
        folder.map(PathBuf::from)
    };
    // Only the session manager has the first one. The others have the same folder without it.
    set("DOMA_STATE")
        .or_else(|| Some(set("XDG_STATE_HOME")?.join("doma")))
        .or_else(|| Some(set("HOME")?.join(".local/state/doma")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::Power as _;
    use std::time::Duration;

    #[tokio::test]
    async fn all_programs_of_a_screen_have_the_same_battery() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("doma/laptop");
        let [taskbar, session] = [0, 1].map(|_| FakePower::following(&file).unwrap());
        assert_eq!(*taskbar.state().borrow(), super::super::desktop());
        let until = async |power: &FakePower, like: fn(&PowerState) -> bool| {
            let mut state = power.state();
            let wait = state.wait_for(like);
            let seen = tokio::time::timeout(Duration::from_secs(10), wait).await;
            seen.unwrap().unwrap().clone()
        };
        std::fs::write(&file, "").unwrap();
        let laptop = until(&taskbar, |state| state.battery.is_some()).await;
        assert_eq!(laptop, *FakePower::laptop().state().borrow());

        let low =
            r#"{"percent": 7, "minutes": 20, "batteries": [{"percent": 7, "turn": "in-use"}]}"#;
        std::fs::write(&file, low).unwrap();
        let low = until(&taskbar, |state| state.batteries.len() == 1).await;
        let battery = low.battery.unwrap();
        assert_eq!((battery.percent, battery.minutes), (7, Some(20)));
        assert_eq!(
            (battery.level, low.batteries[0].turn),
            (Level::Low, Turn::InUse)
        );

        // Each of them hears of the file by itself.
        until(&session, |state| state.batteries.len() == 1).await;
        session.limit_charging(true).await.unwrap();
        let limit = |state: &PowerState| state.charge_limit.is_some_and(|limit| limit.on);
        assert_eq!(until(&taskbar, limit).await.battery.unwrap().percent, 7);
        std::fs::remove_file(&file).unwrap();
        until(&taskbar, |state| state.battery.is_none()).await;
        until(&session, |state| state.battery.is_none()).await;
        assert!(session.limit_charging(true).await.is_err());
    }
}

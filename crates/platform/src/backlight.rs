//! The brightness of the built-in screen.
//!
//! The kernel has it in `/sys/class/backlight`, and logind changes it for the session on screen. [`SystemBacklight`] is the
//! real thing, [`FakeBacklight`] the one for tests and virtual screens. External screens aren't in here.

use crate::client::{Client, PATIENCE, shows};
use crate::fake::{Script, Stage};
use crate::files::Files;
use crate::follow::Task;
use crate::login::logind::{SESSION, client, session};
use crate::{Error, Result};
use rustix::fs::inotify::WatchFlags;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

/// Screens whose brightness can be set. Empty on most desktop computers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BacklightState {
    pub screens: Vec<Screen>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// What the kernel calls it, such as `intel_backlight`.
    pub id: String,
    /// 1 to 100. Never 0, because some screens are off then.
    pub percent: u8,
}

/// The state follows by itself, also when the keys on the computer change it. A request ends when its work is done, and the
/// state shows it then.
#[async_trait::async_trait]
pub trait Backlight: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<BacklightState>;

    /// 0 counts as 1, the darkest that can still be seen.
    async fn set(&self, id: &str, percent: u8) -> Result<()>;
}

/// Below this, some screens can't be read any more.
pub const DARKEST: u8 = 5;

/// Where a key for the brightness leads to from here. The eye sees the first steps better than the last ones. `None` at the
/// end.
pub fn next_brightness(now: u8, up: bool) -> Option<u8> {
    let mut steps = [DARKEST, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100].into_iter();
    match up {
        true => steps.find(|step| *step > now),
        false => steps.rfind(|step| *step < now),
    }
}

const FOLDER: &str = "/sys/class/backlight";

/// The kernel and logind.
#[derive(Debug)]
pub struct SystemBacklight {
    client: Client,
    session: Option<String>,
    folder: PathBuf,
    state: watch::Receiver<BacklightState>,
    _task: Option<Task>,
}

impl SystemBacklight {
    /// `session` is `XDG_SESSION_ID`, if there is one.
    pub async fn start(system_bus: &Connection, session: Option<&str>) -> SystemBacklight {
        SystemBacklight::with(system_bus, session, Path::new(FOLDER), PATIENCE).await
    }

    /// As [`start`](SystemBacklight::start), with another place for the kernel's files and another deadline for answers.
    pub async fn with(
        system_bus: &Connection,
        id: Option<&str>,
        folder: &Path,
        patience: Duration,
    ) -> SystemBacklight {
        let client = client(system_bus, patience);
        let mut screens = find(folder);
        // Nobody could change it without logind, so there is nothing to show. It also keeps the screen of this computer off
        // every virtual screen, which has a bus of its own.
        let session = match screens.is_empty() {
            true => None,
            false => session(&client, id).await,
        };
        if session.is_none() {
            screens.clear();
        }
        let (tell, state) = watch::channel(read(folder, &screens));
        let task = (!screens.is_empty()).then(|| {
            let folder = folder.to_owned();
            Task::spawn(async move {
                if let Err(e) = follow(&folder, &screens, &tell).await {
                    tracing::warn!("changes of the brightness aren't noticed: {e}");
                    // The last value stays, and requests still work.
                    tell.closed().await;
                }
            })
        });
        SystemBacklight {
            client,
            session,
            folder: folder.to_owned(),
            state,
            _task: task,
        }
    }
}

fn number(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The names of the backlights to use. A computer can have several for the same screen, and the kernel's documentation says
/// which one to prefer: what the firmware does, then what the platform does, then the graphics chip.
fn find(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(u8, String)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let kind = std::fs::read_to_string(entry.path().join("type")).ok()?;
            let rank = match kind.trim() {
                "firmware" => 0,
                "platform" => 1,
                _ => 2,
            };
            number(&entry.path().join("max_brightness")).filter(|max| *max > 0)?;
            Some((rank, name))
        })
        .collect();
    found.sort();
    let best = found.first().map(|(rank, _)| *rank);
    found
        .into_iter()
        .filter(|(rank, _)| Some(*rank) == best)
        .map(|(_, name)| name)
        .collect()
}

fn read(folder: &Path, screens: &[String]) -> BacklightState {
    let screens = screens.iter().filter_map(|id| {
        let max = number(&folder.join(id).join("max_brightness")).filter(|max| *max > 0)?;
        let now = number(&folder.join(id).join("brightness"))?;
        Some(Screen {
            id: id.clone(),
            percent: percent(now, max),
        })
    });
    BacklightState {
        screens: screens.collect(),
    }
}

fn percent(now: u64, max: u64) -> u8 {
    ((now.min(max) * 100 + max / 2) / max).clamp(1, 100) as u8
}

/// The kernel's number for a brightness. A screen with few steps moves by at least one, or a key that asks for 5% more would
/// never do anything there.
fn steps(wanted: u8, now: u64, max: u64) -> u64 {
    let wanted = wanted.clamp(1, 100);
    let steps = ((u64::from(wanted) * max + 50) / 100).max(1);
    match wanted.cmp(&percent(now, max)) {
        std::cmp::Ordering::Greater if steps <= now => (now + 1).min(max),
        std::cmp::Ordering::Less if steps >= now => now.saturating_sub(1).max(1),
        _ => steps,
    }
}

/// The kernel reports a change by the screen's own keys on `actual_brightness`, and one by a program on `brightness`.
async fn follow(
    folder: &Path,
    screens: &[String],
    tell: &watch::Sender<BacklightState>,
) -> std::io::Result<()> {
    let files = Files::new()?;
    for id in screens {
        files.watch(&folder.join(id).join("brightness"), WatchFlags::MODIFY)?;
        // Not every driver has it.
        let actual = folder.join(id).join("actual_brightness");
        let _ = files.watch(&actual, WatchFlags::MODIFY);
    }
    loop {
        let now = read(folder, screens);
        tell.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        files.changed().await?;
    }
}

#[async_trait::async_trait]
impl Backlight for SystemBacklight {
    fn state(&self) -> watch::Receiver<BacklightState> {
        self.state.clone()
    }

    async fn set(&self, id: &str, percent: u8) -> Result<()> {
        let known = self.state.borrow().screens.iter().any(|s| s.id == id);
        let (Some(session), true) = (&self.session, known) else {
            return Err(unknown());
        };
        let place = self.folder.join(id);
        let max = number(&place.join("max_brightness")).filter(|max| *max > 0);
        let now = number(&place.join("brightness"));
        let (Some(max), Some(now)) = (max, now) else {
            return Err(unknown());
        };
        let steps = steps(percent, now, max);
        let raw = u32::try_from(steps).map_err(|_| unknown())?;
        self.client
            .ask::<_, ()>(
                session,
                SESSION,
                "SetBrightness",
                &("backlight", id, raw),
                "change the brightness",
            )
            .await?;
        let shown = self::percent(steps, max);
        shows(&self.state, self.client.patience, |state| {
            let mut screens = state.screens.iter();
            screens.any(|screen| screen.id == id && screen.percent == shown)
        })
        .await;
        Ok(())
    }
}

fn unknown() -> Error {
    Error::NotFound("The brightness of this screen can't be changed from here.".into())
}

/// A laptop screen called `fake_backlight`, at 60%.
#[derive(Debug)]
pub struct FakeBacklight {
    stage: Stage<BacklightState>,
}

impl Default for FakeBacklight {
    fn default() -> FakeBacklight {
        FakeBacklight::new()
    }
}

impl FakeBacklight {
    pub fn new() -> FakeBacklight {
        FakeBacklight {
            stage: Stage::new(BacklightState {
                screens: vec![Screen {
                    id: "fake_backlight".into(),
                    percent: 60,
                }],
            }),
        }
    }

    /// A computer whose screens can't be changed from here, as most that aren't laptops.
    pub fn without_screens() -> FakeBacklight {
        FakeBacklight {
            stage: Stage::new(BacklightState::default()),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeBacklight {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Somebody uses the keys on the computer.
    pub fn keys(&self, percent: u8) {
        self.stage.change(|state| {
            for screen in &mut state.screens {
                screen.percent = percent.clamp(1, 100);
            }
        });
    }
}

#[async_trait::async_trait]
impl Backlight for FakeBacklight {
    fn state(&self) -> watch::Receiver<BacklightState> {
        self.stage.state.subscribe()
    }

    async fn set(&self, id: &str, percent: u8) -> Result<()> {
        if !self.stage.state.borrow().screens.iter().any(|s| s.id == id) {
            return Err(unknown());
        }
        self.stage.turn(format!("set {id} {percent}")).await?;
        self.stage.change(|state| {
            for screen in state.screens.iter_mut().filter(|screen| screen.id == id) {
                screen.percent = percent.clamp(1, 100);
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brightness_reads_back_as_it_was_set() {
        for max in [100, 255, 852, 1500, 96_000] {
            for wanted in 1..=100 {
                assert_eq!(percent(steps(wanted, 50, max), max), wanted, "{max}");
            }
        }
    }

    #[test]
    fn a_screen_with_few_steps_always_moves() {
        // 7 steps, 14% each.
        assert_eq!(steps(48, 3, 7), 4);
        assert_eq!(steps(38, 3, 7), 2);
        assert_eq!(steps(43, 3, 7), 3);
        assert_eq!(steps(100, 7, 7), 7);
        assert_eq!(steps(0, 1, 7), 1);
    }

    #[test]
    fn it_never_goes_dark() {
        assert_eq!(steps(0, 500, 1000), 10);
        assert_eq!(steps(0, 5, 10), 1);
        assert_eq!(percent(0, 1000), 1);
    }
}

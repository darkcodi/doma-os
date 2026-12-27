//! The light of a keyboard.
//!
//! The kernel has it in `/sys/class/leds`, and logind changes it for the session on screen. Many laptops change it without
//! asking anybody, as a ThinkPad does with `Fn+Space`. The kernel only tells about that. [`SystemKeyboardLight`] is the real
//! thing, [`FakeKeyboardLight`] the one for tests and virtual screens.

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

/// How bright it is, in the steps that this keyboard has. A ThinkPad has two, and 0 is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    pub level: u32,
    /// At least 1.
    pub most: u32,
}

impl Light {
    /// One step up or down. A keyboard with many steps goes on in ten.
    pub fn beside(self, up: bool) -> u32 {
        let step = self.most.div_ceil(10);
        match up {
            true => (self.level + step).min(self.most),
            false => self.level.saturating_sub(step),
        }
    }

    /// What a single key for it leads to: brighter each time, in at most three steps, and off after the brightest.
    pub fn next(self) -> u32 {
        match self.level >= self.most {
            true => 0,
            false => (self.level + self.most.div_ceil(3)).min(self.most),
        }
    }

    pub fn percent(self) -> u8 {
        (self.level.min(self.most) * 100 / self.most.max(1)) as u8
    }
}

/// The state follows by itself, also when the keyboard changes it. `None`: there is none that could be changed.
#[async_trait::async_trait]
pub trait KeyboardLight: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<Option<Light>>;

    async fn set(&self, level: u32) -> Result<()>;
}

const FOLDER: &str = "/sys/class/leds";
/// What the kernel's documentation wants the names of these lights to end with.
const NAMED: &str = "kbd_backlight";

/// The kernel and logind.
#[derive(Debug)]
pub struct SystemKeyboardLight {
    client: Client,
    /// The session, and what the kernel calls the light.
    place: Option<(String, String)>,
    state: watch::Receiver<Option<Light>>,
    _task: Option<Task>,
}

impl SystemKeyboardLight {
    /// `session` is `XDG_SESSION_ID`, if there is one.
    pub async fn start(system_bus: &Connection, session: Option<&str>) -> SystemKeyboardLight {
        SystemKeyboardLight::with(system_bus, session, Path::new(FOLDER), PATIENCE).await
    }

    /// As [`start`](SystemKeyboardLight::start), with another place for the kernel's files and another deadline for answers.
    pub async fn with(
        system_bus: &Connection,
        id: Option<&str>,
        folder: &Path,
        patience: Duration,
    ) -> SystemKeyboardLight {
        let client = client(system_bus, patience);
        let place = match find(folder) {
            Some(name) => session(&client, id).await.map(|session| (session, name)),
            None => None,
        };
        let folder = place.as_ref().map(|(_, name)| folder.join(name));
        let (tell, state) = watch::channel(folder.as_deref().and_then(read));
        let task = folder.map(|folder| {
            // Before the first look at the light, so that nothing in between is lost.
            let before = by_itself(&folder);
            Task::spawn(async move {
                if let Err(e) = follow(&folder, before, &tell).await {
                    tracing::warn!("changes of the keyboard's light aren't noticed: {e}");
                    // The last value stays, and requests still work.
                    tell.closed().await;
                }
            })
        });
        SystemKeyboardLight {
            client,
            place,
            state,
            _task: task,
        }
    }
}

fn number(path: PathBuf) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The first by its name, such as `tpacpi::kbd_backlight`.
fn find(folder: &Path) -> Option<String> {
    let names = std::fs::read_dir(folder).ok()?.flatten();
    let names = names.filter_map(|entry| entry.file_name().into_string().ok());
    names
        .filter(|name| name.ends_with(NAMED) && read(&folder.join(name)).is_some())
        .min()
}

fn read(light: &Path) -> Option<Light> {
    let most = number(light.join("max_brightness")).filter(|most| *most > 0)?;
    let level = number(light.join("brightness"))?.min(most);
    Some(Light { level, most })
}

/// The last level that the keyboard has chosen, if it ever did.
fn by_itself(light: &Path) -> Option<u32> {
    number(light.join("brightness_hw_changed"))
}

/// The kernel reports what a program has set on `brightness`, and what the keyboard does by itself on
/// `brightness_hw_changed`, which has the new level in it. Not every driver knows that level in `brightness` then.
async fn follow(
    folder: &Path,
    mut before: Option<u32>,
    tell: &watch::Sender<Option<Light>>,
) -> std::io::Result<()> {
    let files = Files::new()?;
    files.watch(&folder.join("brightness"), WatchFlags::MODIFY)?;
    let _ = files.watch(&folder.join("brightness_hw_changed"), WatchFlags::MODIFY);
    loop {
        let (mut now, changed) = (read(folder), by_itself(folder));
        if let (Some(light), Some(level), true) = (&mut now, changed, changed != before) {
            light.level = level.min(light.most);
        }
        before = changed;
        tell.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        files.changed().await?;
    }
}

#[async_trait::async_trait]
impl KeyboardLight for SystemKeyboardLight {
    fn state(&self) -> watch::Receiver<Option<Light>> {
        self.state.clone()
    }

    async fn set(&self, level: u32) -> Result<()> {
        let light = *self.state.borrow();
        let (Some((session, name)), Some(light)) = (&self.place, light) else {
            return Err(unknown());
        };
        let level = level.min(light.most);
        self.client
            .ask::<_, ()>(
                session,
                SESSION,
                "SetBrightness",
                &("leds", name, level),
                "change the light of the keyboard",
            )
            .await?;
        shows(&self.state, self.client.patience, |state| {
            state.is_some_and(|light| light.level == level)
        })
        .await;
        Ok(())
    }
}

fn unknown() -> Error {
    Error::NotFound("This keyboard has no light that can be changed from here.".into())
}

/// The keyboard of a ThinkPad: off, dim and bright. It is off.
#[derive(Debug)]
pub struct FakeKeyboardLight {
    stage: Stage<Option<Light>>,
}

impl Default for FakeKeyboardLight {
    fn default() -> FakeKeyboardLight {
        FakeKeyboardLight {
            stage: Stage::new(Some(Light { level: 0, most: 2 })),
        }
    }
}

impl FakeKeyboardLight {
    pub fn new() -> FakeKeyboardLight {
        FakeKeyboardLight::default()
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// The keyboard changes it by itself.
    pub fn keys(&self, level: u32) {
        self.stage.change(|light| {
            if let Some(light) = light {
                light.level = level.min(light.most);
            }
        });
    }
}

#[async_trait::async_trait]
impl KeyboardLight for FakeKeyboardLight {
    fn state(&self) -> watch::Receiver<Option<Light>> {
        self.stage.state.subscribe()
    }

    async fn set(&self, level: u32) -> Result<()> {
        self.stage.turn(format!("set {level}")).await?;
        self.keys(level);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_keyboard_has_its_own_steps() {
        let round = |most: u32| -> Vec<u32> {
            let mut level = 0;
            let mut all = Vec::new();
            loop {
                level = Light { level, most }.next();
                all.push(level);
                if level == 0 {
                    return all;
                }
            }
        };
        assert_eq!(round(1), [1, 0]);
        assert_eq!(round(2), [1, 2, 0]);
        assert_eq!(round(3), [1, 2, 3, 0]);
        assert_eq!(round(255), [85, 170, 255, 0]);
        let light = |level, most| Light { level, most };
        assert_eq!((light(1, 2).beside(true), light(2, 2).beside(true)), (2, 2));
        assert_eq!(
            (light(1, 2).beside(false), light(0, 2).beside(false)),
            (0, 0)
        );
        assert_eq!(light(255, 255).beside(false), 229);
    }
}

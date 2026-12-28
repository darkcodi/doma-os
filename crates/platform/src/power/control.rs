//! What the session manager does about power, over `os.doma.Session1`: the power mode that counts for now,
//! and the warning when a battery is low.
//!
//! What the owner has chosen for good is in the profile, and whoever shows a setting writes it there. This is for what counts now.

use crate::client::PATIENCE;
use crate::error::{Error, Result};
use crate::fake::{Script, Stage};
use crate::follow::Task;
use doma_bus::SessionProxy;
use doma_bus::types::{BatteryLevel, BatteryWarning, PowerNow, StaysAwake};
use doma_profile::{PowerAction, PowerMode};
use futures_util::StreamExt;
use std::time::Duration;
use tokio::sync::watch;
use zbus::Connection;

#[async_trait::async_trait]
pub trait PowerControl: Send + Sync {
    /// What counts now, and a way to wait for the next change. Everything is empty while no session manager answers, or an older
    /// one, and then there is nothing to show.
    ///
    /// [`BatteryWarning::seconds`] counts from the moment when this changed.
    fn state(&self) -> watch::Receiver<PowerNow>;

    /// Runs in this mode for now. The one of the profile ends that.
    async fn choose_mode(&self, mode: PowerMode) -> Result<()>;

    /// Charges the batteries fully this once.
    async fn charge_fully(&self, on: bool) -> Result<()>;

    /// **Stay on**, although the battery is nearly empty.
    async fn stay_on(&self) -> Result<()>;

    /// **Stay awake**, for so many minutes or with `0` until somebody ends it, or not any longer.
    async fn stay_awake(&self, on: bool, minutes: u32) -> Result<()>;

    /// **Even with the lid closed**, or not. Without **Stay awake**, turning it on turns that on as well.
    async fn stay_awake_with_closed_lid(&self, on: bool) -> Result<()>;
}

/// The session manager, on the session bus.
#[derive(Debug)]
pub struct SessionPower {
    session: SessionProxy<'static>,
    state: watch::Receiver<PowerNow>,
    _following: Task,
}

impl SessionPower {
    /// Doesn't wait for anybody. What counts follows once the session manager has said it.
    pub async fn start(session_bus: &Connection) -> zbus::Result<SessionPower> {
        let session = SessionProxy::builder(session_bus)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let (tell, state) = watch::channel(PowerNow::default());
        // Listens before it asks, so that nothing gets lost in between.
        let mut changes = session.receive_power_changed().await?;
        let mut owners = session.inner().receive_owner_changed().await?;
        let asked = session.clone();
        let following = Task::spawn(async move {
            loop {
                let now = match ask(asked.power()).await {
                    Ok(json) => serde_json::from_str(&json).unwrap_or_default(),
                    Err(_) => PowerNow::default(),
                };
                tell.send_if_modified(|state| {
                    let changed = *state != now;
                    *state = now;
                    changed
                });
                // Another desktop has taken over, or something is new.
                let more = tokio::select! {
                    change = changes.next() => change.is_some(),
                    owner = owners.next() => owner.is_some(),
                };
                if !more {
                    return;
                }
            }
        });
        Ok(SessionPower {
            session,
            state,
            _following: following,
        })
    }
}

/// With a deadline, and a sentence if it doesn't work.
async fn ask<T>(call: impl Future<Output = zbus::Result<T>>) -> Result<T> {
    let answer = tokio::time::timeout(PATIENCE, call).await;
    let answer = answer.map_err(|_| Error::Timeout("The desktop gave no answer.".into()))?;
    answer.map_err(|error| match doma_bus::Error::from(error) {
        doma_bus::Error::Refused(text) => Error::Refused(text),
        doma_bus::Error::Unavailable(text) => Error::Unavailable(text),
        doma_bus::Error::Denied(text) => Error::Denied(text),
        doma_bus::Error::Busy(text) => Error::Busy(text),
        doma_bus::Error::Failed(text) => Error::Failed(text),
        // One that was started before the last update.
        _ => Error::Unavailable("This desktop can't do that until you sign in again.".into()),
    })
}

#[async_trait::async_trait]
impl PowerControl for SessionPower {
    fn state(&self) -> watch::Receiver<PowerNow> {
        self.state.clone()
    }

    async fn choose_mode(&self, mode: PowerMode) -> Result<()> {
        ask(self.session.choose_power_mode(mode.name())).await
    }

    async fn charge_fully(&self, on: bool) -> Result<()> {
        ask(self.session.charge_fully(on)).await
    }

    async fn stay_on(&self) -> Result<()> {
        ask(self.session.stay_on()).await
    }

    async fn stay_awake(&self, on: bool, minutes: u32) -> Result<()> {
        ask(self.session.stay_awake(on, minutes)).await
    }

    async fn stay_awake_with_closed_lid(&self, on: bool) -> Result<()> {
        ask(self.session.stay_awake_with_closed_lid(on)).await
    }
}

/// For tests and virtual screens.
#[derive(Debug)]
pub struct FakePowerControl {
    stage: Stage<PowerNow>,
}

impl Default for FakePowerControl {
    fn default() -> FakePowerControl {
        FakePowerControl::new()
    }
}

impl FakePowerControl {
    /// A computer with all modes, and nobody has chosen another one than the profile's.
    pub fn new() -> FakePowerControl {
        FakePowerControl {
            stage: Stage::new(PowerNow {
                modes: PowerMode::ALL.into(),
                mode: Some(PowerMode::Balanced),
                ..PowerNow::default()
            }),
        }
    }

    /// The session manager warns, as it does with the settings that a profile has from the start.
    pub fn warn(&self, level: BatteryLevel) {
        let (then, seconds) = match level {
            BatteryLevel::Low => (PowerAction::Nothing, None),
            BatteryLevel::NearlyEmpty => (PowerAction::Sleep, Some(60)),
            BatteryLevel::Empty => (PowerAction::ShutDown, None),
        };
        self.change(|now| {
            now.warning = Some(BatteryWarning {
                ups: false,
                level,
                then,
                seconds,
                answered: false,
                percent: None,
            });
        });
    }

    /// The computer was plugged in.
    pub fn end_warning(&self) {
        self.change(|now| now.warning = None);
    }

    /// Changes whatever a test needs.
    pub fn change(&self, change: impl FnOnce(&mut PowerNow)) {
        self.stage.change(change);
    }

    /// What it was asked, such as `mode:performance`, `charge-fully:off`, `stay-on` or `stay-awake:60 minutes`, and how it answers.
    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// For another deadline than the usual one, with [`Script::never`].
    pub fn patience(mut self, patience: Duration) -> FakePowerControl {
        self.stage.patience = patience;
        self
    }
}

#[async_trait::async_trait]
impl PowerControl for FakePowerControl {
    fn state(&self) -> watch::Receiver<PowerNow> {
        self.stage.state.subscribe()
    }

    async fn choose_mode(&self, mode: PowerMode) -> Result<()> {
        self.stage.turn(format!("mode:{}", mode.name())).await?;
        self.change(|now| {
            now.mode = Some(mode);
            // As if it were plugged in.
            now.for_now = Some(mode).filter(|mode| *mode != PowerMode::Balanced);
        });
        Ok(())
    }

    async fn charge_fully(&self, on: bool) -> Result<()> {
        let word = if on { "on" } else { "off" };
        self.stage.turn(format!("charge-fully:{word}")).await?;
        self.change(|now| now.charging_fully = on);
        Ok(())
    }

    async fn stay_on(&self) -> Result<()> {
        self.stage.turn("stay-on".into()).await?;
        self.change(|now| {
            if let Some(warning) = &mut now.warning {
                warning.answered = true;
                warning.seconds = None;
            }
        });
        Ok(())
    }

    async fn stay_awake(&self, on: bool, minutes: u32) -> Result<()> {
        let word = match (on, minutes) {
            (false, _) => "off".into(),
            (true, 0) => "on".into(),
            (true, minutes) => format!("{minutes} minutes"),
        };
        self.stage.turn(format!("stay-awake:{word}")).await?;
        // At 15:40 on the day of the design.
        let until = (minutes > 0).then_some(1_798_123_200);
        self.change(|now| {
            let closed_lid = now.awake.is_some_and(|before| before.closed_lid);
            now.awake = on.then_some(StaysAwake {
                until,
                minutes,
                closed_lid,
            });
        });
        Ok(())
    }

    async fn stay_awake_with_closed_lid(&self, on: bool) -> Result<()> {
        let word = if on { "on" } else { "off" };
        self.stage.turn(format!("closed-lid:{word}")).await?;
        self.change(|now| now.awake = StaysAwake::with_closed_lid(now.awake, on));
        Ok(())
    }
}

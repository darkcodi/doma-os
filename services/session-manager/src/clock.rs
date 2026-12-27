//! The time zone, and whether the time comes from the internet. Both count as soon as they are in the profile, without a new
//! version of the system. What counted last is there again after a restart, which is the part of `nix/modules/clock.nix`.
//!
//! This is only for a real session. A session in a window or on a virtual screen leaves the clock of the computer alone.

use crate::surroundings;
use doma_platform::region::{Region, SystemRegion};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::sync::watch;

/// What the profile says about the clock. `None` is for what it doesn't say, such as that of an earlier version.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Clock {
    pub time_zone: Option<String>,
    pub automatic: Option<bool>,
}

impl Clock {
    /// Reads `system` of the profile.
    pub fn parse(system: &serde_json::Value) -> Clock {
        Clock {
            time_zone: system
                .get("time-zone")
                .and_then(|zone| Some(zone.as_str()?.to_owned())),
            automatic: system.get("automatic-time").and_then(|on| on.as_bool()),
        }
    }
}

/// Puts into effect what the profile says, every time that changes. `region` is only asked for then, so that at rest nothing
/// is open and nothing wakes up.
pub async fn follow<R: Future<Output = Option<Box<dyn Region>>>>(
    mut wanted: watch::Receiver<Clock>,
    region: impl Fn() -> R,
) {
    // One that the system refuses isn't tried again before the profile has another one.
    let mut refused = None;
    loop {
        let clock = wanted.borrow_and_update().clone();
        if clock != Clock::default()
            && let Some(region) = region().await
        {
            apply(&*region, clock, &mut refused).await;
        }
        if wanted.changed().await.is_err() {
            return;
        }
    }
}

async fn apply(region: &dyn Region, clock: Clock, refused: &mut Option<String>) {
    let now = region.state().borrow().clone();
    if *refused != clock.time_zone {
        *refused = None;
    }
    if let Some(zone) = clock.time_zone
        && now.time_zone.as_ref() != Some(&zone)
        && refused.as_ref() != Some(&zone)
    {
        match region.set_time_zone(&zone).await {
            Ok(()) => tracing::info!("the time zone is {zone} now"),
            Err(e) => {
                tracing::warn!("the time zone doesn't change to {zone}: {e}");
                *refused = Some(zone);
            }
        }
    }
    // Without an answer, the system gets its time some other way, and that is up to whoever has set it up.
    if let Some(on) = clock.automatic
        && now.automatic == Some(!on)
    {
        let what = if on { "comes" } else { "doesn't come" };
        match region.set_automatic(on).await {
            Ok(()) => tracing::info!("the time {what} from the internet from now on"),
            Err(e) => tracing::warn!("{e}"),
        }
    }
}

/// The clock of this computer. `persistent` is where it keeps what has to outlast a restart.
pub async fn region(persistent: PathBuf) -> Option<Box<dyn Region>> {
    match surroundings::system_bus().await {
        Ok(bus) => Some(Box::new(SystemRegion::with(
            &bus,
            Path::new("/etc"),
            &persistent.join("doma/clock"),
            doma_platform::PATIENCE,
        ))),
        Err(e) => {
            tracing::warn!("the clock stays as it is: {e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::Error;
    use doma_platform::region::{FakeRegion, RegionState};
    use serde_json::json;
    use std::sync::Arc;

    /// One computer, asked again each time.
    struct Same(Arc<FakeRegion>);

    #[async_trait::async_trait]
    impl Region for Same {
        fn state(&self) -> watch::Receiver<RegionState> {
            self.0.state()
        }
        async fn time_zones(&self) -> doma_platform::Result<Vec<String>> {
            self.0.time_zones().await
        }
        async fn set_time_zone(&self, name: &str) -> doma_platform::Result<()> {
            self.0.set_time_zone(name).await
        }
        async fn set_automatic(&self, on: bool) -> doma_platform::Result<()> {
            self.0.set_automatic(on).await
        }
        async fn set_time(&self, to: jiff::Timestamp) -> doma_platform::Result<()> {
            self.0.set_time(to).await
        }
    }

    /// What the computer in Berlin is asked for when the profile says these, one after the other.
    async fn asked(computer: FakeRegion, profiles: &[serde_json::Value]) -> Vec<String> {
        let computer = Arc::new(computer);
        let (tell, wanted) = watch::channel(Clock::default());
        let region = || async { Some(Box::new(Same(computer.clone())) as Box<dyn Region>) };
        let mut following = std::pin::pin!(follow(wanted, region));
        for profile in profiles {
            tell.send_replace(Clock::parse(profile));
            // The fake answers at once, so this goes on until it waits for the next profile.
            tokio::select! {
                biased;
                () = &mut following => unreachable!("the profile can still change"),
                () = std::future::ready(()) => {}
            }
        }
        drop(tell);
        following.await;
        computer.script().calls()
    }

    #[tokio::test]
    async fn the_computer_gets_what_differs_from_the_profile() {
        let profiles = [
            json!({"time-zone": "Europe/Berlin", "automatic-time": true}),
            json!({"time-zone": "Asia/Tokyo", "automatic-time": true}),
            json!({"time-zone": "Asia/Tokyo", "automatic-time": false}),
            json!({"time-zone": "UTC", "automatic-time": true}),
        ];
        assert_eq!(
            asked(FakeRegion::new(), &profiles).await,
            [
                "set-time-zone Asia/Tokyo",
                "set-automatic false",
                "set-time-zone UTC",
                "set-automatic true",
            ]
        );
    }

    #[tokio::test]
    async fn a_profile_that_doesnt_say_it_changes_nothing() {
        let profiles = [
            json!({}),
            json!({"kernel": "latest"}),
            json!({"time-zone": 7}),
        ];
        assert!(asked(FakeRegion::new(), &profiles).await.is_empty());
    }

    #[tokio::test]
    async fn what_the_system_refuses_is_tried_once() {
        let computer = FakeRegion::new();
        computer.script().fail(Error::Refused("Built in.".into()));
        let profiles = [
            json!({"time-zone": "Asia/Tokyo"}),
            json!({"time-zone": "Asia/Tokyo", "automatic-time": false}),
            // Whoever chooses it again after another one wants another try.
            json!({"time-zone": "UTC", "automatic-time": false}),
            json!({"time-zone": "Asia/Tokyo", "automatic-time": false}),
        ];
        assert_eq!(
            asked(computer, &profiles).await,
            [
                "set-time-zone Asia/Tokyo",
                "set-automatic false",
                "set-time-zone UTC",
                "set-time-zone Asia/Tokyo",
            ]
        );
    }
}

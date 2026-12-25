use crate::bus::Bus;
use crate::mock::{Call, Mock};
use crate::{PATIENCE, contract, until};
use doma_platform::Error;
use doma_platform::region::{FakeRegion, Region, RegionState, SystemRegion};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[async_trait::async_trait]
trait World: Sync {
    fn region(&self) -> &dyn Region;
    /// A new version of the system changes both.
    async fn change(&self, time_zone: &str, language: &str);
    fn profile_decides(&self);
    fn deny(&self);
    fn never(&self);
}

contract!(
    knows_the_time_zone_and_the_language,
    changes_the_time_zone,
    notices_a_new_version_of_the_system,
    says_when_the_profile_decides,
    a_refusal_changes_nothing,
    gives_up_on_an_answer_that_never_comes,
);

fn state(time_zone: &str, language: &str) -> RegionState {
    RegionState {
        time_zone: Some(time_zone.into()),
        language: Some(language.into()),
    }
}

async fn knows_the_time_zone_and_the_language(world: &dyn World) {
    let now = world.region().state().borrow().clone();
    assert_eq!(now, state("Europe/Berlin", "en_US.UTF-8"));
    let zones = world.region().time_zones().await.unwrap();
    assert!(
        zones.is_sorted() && zones.iter().any(|zone| zone == "Asia/Tokyo"),
        "{zones:?}"
    );
}

async fn changes_the_time_zone(world: &dyn World) {
    let region = world.region();
    region.set_time_zone("Asia/Tokyo").await.unwrap();
    assert_eq!(*region.state().borrow(), state("Asia/Tokyo", "en_US.UTF-8"));
    let absent = region.set_time_zone("Mars/Base").await;
    assert_eq!(
        absent,
        Err(Error::NotFound(
            "There is no time zone called Mars/Base.".into()
        ))
    );
    assert_eq!(*region.state().borrow(), state("Asia/Tokyo", "en_US.UTF-8"));
}

async fn notices_a_new_version_of_the_system(world: &dyn World) {
    let mut now = world.region().state();
    world.change("Europe/London", "de_DE.UTF-8").await;
    until(&mut now, |s| *s == state("Europe/London", "de_DE.UTF-8")).await;
}

async fn says_when_the_profile_decides(world: &dyn World) {
    world.profile_decides();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert_eq!(
        answer,
        Err(Error::Refused(
            "The time zone comes from your profile. Change it there.".into()
        ))
    );
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    world.deny();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(
        *world.region().state().borrow(),
        state("Europe/Berlin", "en_US.UTF-8")
    );
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
}

struct Fake(FakeRegion);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeRegion::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn region(&self) -> &dyn Region {
        &self.0
    }
    async fn change(&self, time_zone: &str, language: &str) {
        self.0.change(time_zone, language);
    }
    fn profile_decides(&self) {
        let text = "The time zone comes from your profile. Change it there.";
        self.0.script().fail(Error::Refused(text.into()));
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
}

// timedated's stand-in, and a folder that looks like `/etc`. What it does follows its manual page.

const TIME: &str = "org.freedesktop.timedate1";

struct Real {
    _bus: Bus,
    time: Mock,
    etc: TempDir,
    region: SystemRegion,
}

/// Both NixOS and timedated put a new link in the place of the old one.
fn put(etc: &Path, time_zone: &str) {
    let new = etc.join("new");
    symlink(format!("/etc/zoneinfo/{time_zone}"), &new).unwrap();
    fs::rename(&new, etc.join("localtime")).unwrap();
}

async fn answer(etc: PathBuf, call: Call) {
    match call.what.as_str() {
        "ListTimezones" => {
            let zones = vec!["UTC", "Europe/London", "Europe/Berlin", "Asia/Tokyo"];
            call.answer(&zones).await;
        }
        "SetTimezone" => {
            let body = call.message.body();
            let (name, interactive): (String, bool) = body.deserialize().unwrap();
            assert!(!interactive);
            if name.starts_with("Mars") {
                let name = "org.freedesktop.DBus.Error.InvalidArgs";
                let text = "Invalid or not installed time zone 'Mars/Base'";
                return call.refuse(name, text).await;
            }
            put(&etc, &name);
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let etc = tempfile::tempdir().unwrap();
        put(etc.path(), "Europe/Berlin");
        fs::write(etc.path().join("locale.conf"), "LANG=en_US.UTF-8\n").unwrap();
        let folder = etc.path().to_owned();
        let time = Mock::new(TIME, None, move |call| answer(folder.clone(), call));
        time.start(&bus).await;
        let region = SystemRegion::with(&bus.connect().await, etc.path(), PATIENCE);
        Real {
            _bus: bus,
            time,
            etc,
            region,
        }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn region(&self) -> &dyn Region {
        &self.region
    }
    async fn change(&self, time_zone: &str, language: &str) {
        put(self.etc.path(), time_zone);
        let new = self.etc.path().join("new");
        fs::write(&new, format!("LANG={language}\n")).unwrap();
        fs::rename(&new, self.etc.path().join("locale.conf")).unwrap();
    }
    fn profile_decides(&self) {
        let text =
            "Changing timezone via systemd is not supported when it is set in NixOS configuration.";
        self.time
            .fail("org.freedesktop.DBus.Error.NotSupported", text);
    }
    fn deny(&self) {
        self.time.fail(
            "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
            "Interactive authentication required.",
        );
    }
    fn never(&self) {
        self.time.never();
    }
}

#[tokio::test]
async fn the_time_zone_is_known_without_the_service() {
    crate::soon(async {
        let real = Real::new().await;
        real.time.stop().await;
        let mut now = real.region.state();
        real.change("UTC", "en_US.UTF-8").await;
        until(&mut now, |s| s.time_zone.as_deref() == Some("UTC")).await;
        let answer = real.region.set_time_zone("Asia/Tokyo").await;
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    })
    .await;
}
